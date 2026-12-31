//! `transformES2015`: what ES5 and before have no syntax for.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::chars::skip_trivia;
use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::flatten::Flattener;
use super::helpers;
use super::{Options, Resolver};
use crate::factory::{visit_each_child, visit_list, Factory, NameKind, Visited, Visitor};
use crate::node::{emit as ef, SYNTHESIZED};

#[path = "es2015_classes.rs"]
mod classes;
#[path = "es2015_loops.rs"]
mod loops;
#[path = "es2015_substitute.rs"]
mod substitute;

pub(super) use loops::LoopState;
pub use substitute::substitute;

// `HierarchyFacts`
const FUNCTION: u32 = 1;
const ARROW_FUNCTION: u32 = 2;
const ASYNC_FUNCTION_BODY: u32 = 4;
const NON_STATIC_CLASS_ELEMENT: u32 = 8;
const EXPORTED_VARIABLE_STATEMENT: u32 = 32;
const TOP_LEVEL: u32 = 64;
const ITERATION_STATEMENT: u32 = 256;
const ITERATION_STATEMENT_BLOCK: u32 = 512;
const FOR_STATEMENT: u32 = 2048;
const FOR_IN_OR_OF_STATEMENT: u32 = 4096;
const CONSTRUCTOR_WITH_SUPER: u32 = 8192;
const STATIC_INITIALIZER: u32 = 16384;
const NEW_TARGET: u32 = 32768;
const LEXICAL_THIS: u32 = 65536;
const CAPTURED_LEXICAL_THIS: u32 = 131072;

pub(super) fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub(super) struct Es2015<'a> {
    pub f: &'a mut Factory,
    pub resolver: &'a mut dyn Resolver,
    pub options: &'a Options,
    text: &'a [u16],
    facts: u32,
    pub loops: Option<Box<LoopState>>,
    /// The temporaries to declare in each function being visited.
    hoisted: Vec<Vec<NodeId>>,
    /// The variables of the tagged templates, declared at the end of the file.
    templates: Vec<NodeId>,
    /// The `_super` identifiers made here.
    synthetic_super: HashSet<NodeId>,
    captured_this: HashSet<NodeId>,
    /// The names made for parsed nodes (`getGeneratedNameForNode`).
    node_names: HashMap<NodeId, usize>,
    node_temporaries: HashMap<NodeId, NodeId>,
    this_name: Option<usize>,
    super_name: Option<usize>,
    new_target_name: Option<usize>,
    /// How many helpers have been asked for, which orders them.
    asked: u32,
    pub unsupported: bool,
    /// Whether `this` and block-scoped names are written as other names in places.
    pub captures_this: bool,
    pub renames: bool,
}

/// What the transform leaves for when the file is whole.
pub struct Substitute {
    pub unsupported: bool,
    pub captures_this: bool,
    pub renames: bool,
    pub this_name: Option<usize>,
}

pub fn transform(f: &mut Factory, resolver: &mut dyn Resolver, options: &Options, text: &[u16]) -> Substitute {
    let mut t = Es2015 {
        f,
        resolver,
        options,
        text,
        facts: 0,
        loops: None,
        hoisted: Vec::new(),
        templates: Vec::new(),
        synthetic_super: HashSet::default(),
        captured_this: HashSet::default(),
        node_names: HashMap::default(),
        node_temporaries: HashMap::default(),
        this_name: None,
        super_name: None,
        new_target_name: None,
        asked: 0,
        unsupported: false,
        captures_this: false,
        renames: false,
    };
    if !t.f.tree.is_declaration_file {
        t.source_file();
    }
    Substitute { unsupported: t.unsupported, captures_this: t.captures_this, renames: t.renames, this_name: t.this_name }
}

impl Visitor for Es2015<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        self.node(n, false)
    }
}

impl Flattener for Es2015<'_> {
    fn f(&self) -> &Factory {
        self.f
    }

    fn fm(&mut self) -> &mut Factory {
        self.f
    }

    fn visit_one(&mut self, n: NodeId) -> NodeId {
        self.one(n)
    }

    fn flatten_temporary(&mut self, declare: bool) -> NodeId {
        self.temporary(declare)
    }

    fn declare_temporary(&mut self, name: NodeId) {
        if let Some(scope) = self.hoisted.last_mut() {
            scope.push(name);
        }
    }

    fn flatten_assign(&mut self, target: NodeId, value: NodeId, location: NodeId, original: NodeId) -> NodeId {
        let target = self.one(target);
        let assignment = self.ranged_assign(target, value, location);
        if original != 0 {
            self.f.set_original(assignment, original);
        }
        assignment
    }

    fn read_arrays(&self) -> bool {
        self.options.downlevel_iteration
    }

    fn helper_order(&mut self, _place: u32) -> u32 {
        self.asked += 1;
        (1 << 30) + self.asked
    }
}

impl Es2015<'_> {
    // ---- the pieces --------------------------------------------------------------------------

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn list_range(&self, n: NodeId, field: F) -> (i32, i32) {
        self.f.tree.list(n, field).map_or((-1, -1), |l| (l.pos, l.end))
    }

    fn pos(&self, n: NodeId) -> u32 {
        self.f.tree.node(n).pos
    }

    fn end(&self, n: NodeId) -> u32 {
        self.f.tree.node(n).end
    }

    fn has_modifier(&self, n: NodeId, kind: u16) -> bool {
        self.f.tree.elements(n, F::Modifiers).iter().any(|&m| self.f.tree.kind(m) == kind)
    }

    fn one_with(&mut self, n: NodeId, unused: bool) -> NodeId {
        if n == 0 {
            return 0;
        }
        match self.node(n, unused) {
            Visited::One(e) => e,
            Visited::Many(mut e) => {
                if e.len() == 1 {
                    e.remove(0)
                } else {
                    // `liftToBlock`
                    let list = self.f.list(e);
                    self.f.make(k::BLOCK, &[(F::Statements, list)])
                }
            }
            Visited::Removed => 0,
        }
    }

    fn one(&mut self, n: NodeId) -> NodeId {
        self.one_with(n, false)
    }

    /// A statement where exactly one is expected.
    fn statement(&mut self, n: NodeId) -> NodeId {
        let new = self.one(n);
        if new == 0 && n != 0 {
            let empty = self.f.make(k::EMPTY_STATEMENT, &[]);
            self.f.range_of(empty, n);
            empty
        } else {
            new
        }
    }

    fn each(&mut self, n: NodeId) -> NodeId {
        visit_each_child(self, n)
    }

    /// The node with one child visited as an expression whose value nothing reads.
    fn each_unused(&mut self, n: NodeId, field: F) -> NodeId {
        let child = self.child(n, field);
        let new = self.one_with(child, true);
        self.f.update(n, &[(field, new)])
    }

    fn visit_slot(&mut self, n: NodeId, field: F) -> u32 {
        let slot = self.f.tree.slot(n, field);
        visit_list(self, slot, |t, n| t.visit(n))
    }

    fn visit_all(&mut self, nodes: &[NodeId]) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &node in nodes {
            match self.visit(node) {
                Visited::One(e) => out.push(e),
                Visited::Many(e) => out.extend(e),
                Visited::Removed => {}
            }
        }
        out
    }

    fn temporary(&mut self, declare: bool) -> NodeId {
        let name = self.f.temporary();
        if declare {
            self.hoist(name);
        }
        name
    }

    fn hoist(&mut self, name: NodeId) {
        if let Some(scope) = self.hoisted.last_mut() {
            scope.push(name);
        }
    }

    fn this(&mut self) -> NodeId {
        self.f.token(k::THIS_KEYWORD)
    }

    /// `createActualThis`: `this` that stays `this`.
    fn actual_this(&mut self) -> NodeId {
        let this = self.this();
        self.f.add_emit_flags(this, ef::NO_SUBSTITUTION);
        this
    }

    fn keyword(&mut self, kind: u16) -> NodeId {
        self.f.token(kind)
    }

    fn number(&mut self, value: usize) -> NodeId {
        self.f.number(&value.to_string())
    }

    fn string_of(&mut self, text: &str) -> NodeId {
        self.f.string(&units(text))
    }

    fn property(&mut self, object: NodeId, name: NodeId) -> NodeId {
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
    }

    fn member(&mut self, object: NodeId, name: &str) -> NodeId {
        let name = self.f.identifier(&units(name));
        self.property(object, name)
    }

    fn element(&mut self, object: NodeId, index: NodeId) -> NodeId {
        self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, index)])
    }

    fn method(&mut self, object: NodeId, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let callee = self.member(object, name);
        self.call(callee, arguments)
    }

    fn comma(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::COMMA_TOKEN, right)
    }

    /// `inlineExpressions`
    fn inline_all(&mut self, expressions: Vec<NodeId>) -> NodeId {
        if expressions.len() > 10 {
            let list = self.f.list(expressions);
            return self.f.make(k::COMMA_LIST_EXPRESSION, &[(F::Elements, list)]);
        }
        let mut joined = 0;
        for expression in expressions {
            joined = if joined == 0 { expression } else { self.comma(joined, expression) };
        }
        joined
    }

    fn expression_statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
    }

    fn return_statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::RETURN_STATEMENT, &[(F::Expression, expression)])
    }

    fn block(&mut self, statements: Vec<NodeId>, multi_line: bool) -> NodeId {
        let list = self.f.list(statements);
        self.block_of(list, multi_line)
    }

    fn block_of(&mut self, list: u32, multi_line: bool) -> NodeId {
        let block = self.f.make(k::BLOCK, &[(F::Statements, list)]);
        if multi_line {
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        }
        block
    }

    fn declaration(&mut self, name: NodeId, initializer: NodeId) -> NodeId {
        self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, initializer)])
    }

    fn declaration_list(&mut self, declarations: Vec<NodeId>) -> NodeId {
        let list = self.f.list(declarations);
        self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, list)])
    }

    fn variable_statement(&mut self, declarations: Vec<NodeId>) -> NodeId {
        let list = self.declaration_list(declarations);
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    fn start_on_new_line(&mut self, n: NodeId) {
        self.f.info(n).starts_on_new_line = Some(true);
    }

    /// Asks for a helper that has no priority.
    fn helper(&mut self, text: &'static str, name: &str, arguments: Vec<NodeId>) -> NodeId {
        self.asked += 1;
        self.f.helper_at((1 << 30) + self.asked, text);
        let callee = self.f.helper_name(name);
        self.call(callee, arguments)
    }

    // ---- names -------------------------------------------------------------------------------

    fn name_of(&mut self, name: &mut Option<usize>, base: &str) -> usize {
        match *name {
            Some(id) => id,
            None => {
                let id = self.f.named(base, NameKind::OfTheFile);
                *name = Some(id);
                id
            }
        }
    }

    fn captured_this_name(&mut self) -> NodeId {
        let mut name = self.this_name;
        let id = self.name_of(&mut name, "_this");
        self.this_name = name;
        let node = self.f.ordered_identifier(id);
        self.captured_this.insert(node);
        node
    }

    fn super_name(&mut self) -> NodeId {
        let mut name = self.super_name;
        let id = self.name_of(&mut name, "_super");
        self.super_name = name;
        let node = self.f.ordered_identifier(id);
        self.synthetic_super.insert(node);
        node
    }

    fn new_target(&mut self) -> NodeId {
        let mut name = self.new_target_name;
        let id = self.name_of(&mut name, "_newTarget");
        self.new_target_name = name;
        self.f.ordered_identifier(id)
    }

    /// `createUniqueName`: a name numbered where it is written.
    fn unique(&mut self, base: &str) -> usize {
        self.f.named(base, NameKind::Numbered)
    }

    fn named(&mut self, id: usize) -> NodeId {
        self.f.ordered_identifier(id)
    }

    /// The name `getGeneratedNameForNode` gives for an identifier.
    fn node_name_id(&mut self, node: NodeId) -> usize {
        if let Some(&id) = self.node_names.get(&node) {
            return id;
        }
        let base = String::from_utf16_lossy(&self.f.id_text(node));
        let id = self.f.named(&base, NameKind::Numbered);
        self.node_names.insert(node, id);
        id
    }

    /// `getGeneratedNameForNode`
    fn generated_for(&mut self, node: NodeId) -> NodeId {
        match self.kind(node) {
            k::IDENTIFIER => {
                let id = self.node_name_id(node);
                self.f.ordered_identifier(id)
            }
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => {
                // The name is picked for what the node was first (`getNodeForGeneratedName`).
                let first = self.f.original(node);
                if matches!(self.kind(first), k::CLASS_DECLARATION | k::FUNCTION_DECLARATION) {
                    let name = self.child(first, F::Name);
                    if name != 0 && self.kind(name) == k::IDENTIFIER {
                        return self.generated_for(name);
                    }
                }
                let id = match self.node_names.get(&node) {
                    Some(&id) => id,
                    None => {
                        let base = if matches!(self.kind(node), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) { "class" } else { "function" };
                        let base = if self.has_modifier(node, k::DEFAULT_KEYWORD) && self.child(node, F::Name) == 0 { "default" } else { base };
                        let id = self.f.named(base, NameKind::Numbered);
                        self.node_names.insert(node, id);
                        id
                    }
                };
                self.f.ordered_identifier(id)
            }
            _ => match self.node_temporaries.get(&node) {
                Some(&name) => name,
                None => {
                    let name = self.f.temporary();
                    self.node_temporaries.insert(node, name);
                    name
                }
            },
        }
    }

    /// `getAssignedName`: what an anonymous function or class is assigned to.
    fn assigned_name_of(&self, node: NodeId) -> NodeId {
        let original = self.f.original(node);
        if !matches!(self.f.tree.kind(original), k::CLASS_EXPRESSION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
            return 0;
        }
        let parent = self.f.tree.node(original).parent;
        if parent == 0 {
            return 0;
        }
        let name = match self.f.tree.kind(parent) {
            k::PROPERTY_ASSIGNMENT | k::BINDING_ELEMENT => self.f.tree.child(parent, F::Name),
            k::BINARY_EXPRESSION if self.f.tree.child(parent, F::Right) == original => {
                let left = self.f.tree.child(parent, F::Left);
                match self.f.tree.kind(left) {
                    k::IDENTIFIER => left,
                    k::PROPERTY_ACCESS_EXPRESSION => self.f.tree.child(left, F::Name),
                    _ => 0,
                }
            }
            k::VARIABLE_DECLARATION => self.f.tree.child(parent, F::Name),
            _ => 0,
        };
        if name != 0 && self.f.tree.kind(name) == k::IDENTIFIER {
            name
        } else {
            0
        }
    }

    /// `getName`: the name of a declaration, or one made for it.
    fn declaration_name(&mut self, node: NodeId, extra: u32) -> NodeId {
        let mut name = self.child(node, F::Name);
        if name == 0 {
            name = self.assigned_name_of(node);
        }
        if name != 0 && self.kind(name) == k::IDENTIFIER && !self.f.is_temporary(name) {
            let clone = self.f.clone_node(name);
            self.f.range_of(clone, name);
            if extra != 0 {
                self.f.add_emit_flags(clone, extra);
            }
            clone
        } else if name != 0 {
            name
        } else {
            self.generated_for(node)
        }
    }

    /// `getInternalName`, which has no comments or source map of its own.
    fn internal_name(&mut self, node: NodeId) -> NodeId {
        self.declaration_name(node, ef::LOCAL_NAME | ef::INTERNAL_NAME | ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP)
    }

    /// `getLocalName`, likewise.
    fn local_name(&mut self, node: NodeId) -> NodeId {
        self.declaration_name(node, ef::LOCAL_NAME | ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP)
    }

    // ---- facts -------------------------------------------------------------------------------

    fn enter(&mut self, exclude: u32, include: u32) -> u32 {
        let ancestor = self.facts;
        self.facts = (self.facts & !exclude | include) & 32767;
        ancestor
    }

    fn exit(&mut self, ancestor: u32, exclude: u32, include: u32) {
        self.facts = (self.facts & !exclude | include) & !32767 | ancestor;
    }

    /// `ContainsLexicalThis`: `this` that a function around the node would give it.
    fn contains_lexical_this(&self, n: NodeId) -> bool {
        let kind = self.f.tree.kind(n);
        match kind {
            k::THIS_KEYWORD => true,
            // A call of a `super` method passes `this` on.
            k::CALL_EXPRESSION if self.is_super_property(self.f.tree.child(n, F::Expression)) => true,
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => false,
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let name = self.f.tree.child(n, F::Name);
                name != 0 && self.f.tree.kind(name) == k::COMPUTED_PROPERTY_NAME && self.contains_lexical_this(name)
            }
            k::CONSTRUCTOR | k::PROPERTY_DECLARATION => false,
            _ => self.f.tree.for_each_child(n, &mut |c| self.contains_lexical_this(c)),
        }
    }

    /// `ContainsLexicalSuper`
    fn contains_lexical_super(&self, n: NodeId) -> bool {
        match self.f.tree.kind(n) {
            k::SUPER_KEYWORD => true,
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::CONSTRUCTOR | k::PROPERTY_DECLARATION => false,
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let name = self.f.tree.child(n, F::Name);
                name != 0 && self.f.tree.kind(name) == k::COMPUTED_PROPERTY_NAME && self.contains_lexical_super(name)
            }
            _ => self.f.tree.for_each_child(n, &mut |c| self.contains_lexical_super(c)),
        }
    }

    fn contains_yield(&self, n: NodeId) -> bool {
        match self.f.tree.kind(n) {
            k::YIELD_EXPRESSION => true,
            kind if u::is_function_like_kind(kind) => false,
            _ => self.f.tree.for_each_child(n, &mut |c| self.contains_yield(c)),
        }
    }

    // ---- prologues ---------------------------------------------------------------------------

    fn is_directive(&self, n: NodeId) -> bool {
        self.f.tree.kind(n) == k::EXPRESSION_STATEMENT && self.f.tree.kind(self.f.tree.child(n, F::Expression)) == k::STRING_LITERAL
    }

    fn is_custom_prologue(&self, n: NodeId) -> bool {
        self.f.custom_prologue.contains(&n) || self.f.emit_flags(n) & ef::CUSTOM_PROLOGUE != 0
    }

    fn is_hoisted_variable_statement(&self, n: NodeId) -> bool {
        if !self.is_custom_prologue(n) || self.f.tree.kind(n) != k::VARIABLE_STATEMENT {
            return false;
        }
        let list = self.f.tree.child(n, F::DeclarationList);
        self.f.tree.elements(list, F::Declarations).iter().all(|&d| {
            self.f.tree.kind(self.f.tree.child(d, F::Name)) == k::IDENTIFIER && self.f.tree.child(d, F::Initializer) == 0
        })
    }

    fn copy_directives(&self, source: &[NodeId], target: &mut Vec<NodeId>) -> usize {
        let count = source.iter().take_while(|&&s| self.is_directive(s)).count();
        target.extend_from_slice(&source[..count]);
        count
    }

    fn copy_custom_prologue(&mut self, source: &[NodeId], target: &mut Vec<NodeId>, mut at: usize, filter: fn(&Self, NodeId) -> bool) -> usize {
        while at < source.len() && self.is_custom_prologue(source[at]) && filter(self, source[at]) {
            let statement = source[at];
            match self.visit(statement) {
                Visited::One(e) => target.push(e),
                Visited::Many(e) => target.extend(e),
                Visited::Removed => {}
            }
            at += 1;
        }
        at
    }

    /// `insertStatementsAfterCustomPrologue`
    fn after_custom_prologue(&self, statements: &mut Vec<NodeId>, new: Vec<NodeId>) {
        let at = statements.iter().take_while(|&&s| self.is_directive(s) || self.is_custom_prologue(s)).count();
        statements.splice(at..at, new);
    }

    /// `mergeLexicalEnvironment` with the variables that were hoisted.
    fn merge_lexical(&mut self, statements: &mut Vec<NodeId>, names: Vec<NodeId>) {
        if names.is_empty() {
            return;
        }
        let statement = self.f.declare_variables(Vec::new(), names)[0];
        let mut at = statements.iter().take_while(|&&s| self.is_directive(s)).count();
        at += statements[at..].iter().take_while(|&&s| self.is_custom_prologue(s) && self.f.tree.kind(s) == k::FUNCTION_DECLARATION).count();
        at += statements[at..].iter().take_while(|&&s| self.is_hoisted_variable_statement(s)).count();
        statements.insert(at, statement);
    }

    // ---- the file ----------------------------------------------------------------------------

    fn source_file(&mut self) {
        let root = self.f.tree.root;
        let ancestor = self.enter(8064, TOP_LEVEL);
        let source = self.elements(root, F::Statements);
        let mut prologue = Vec::new();
        let mut statements = Vec::new();
        self.hoisted.push(Vec::new());
        let at = self.copy_directives(&source, &mut prologue);
        let at = self.copy_custom_prologue(&source, &mut prologue, at, |_, _| true);
        statements.extend(self.visit_all(&source[at..]));
        if !self.templates.is_empty() {
            let declarations = std::mem::take(&mut self.templates);
            statements.push(self.variable_statement(declarations));
        }
        let names = self.hoisted.pop().unwrap_or_default();
        self.merge_lexical(&mut prologue, names);
        self.capture_this_if_needed(&mut prologue, root);
        self.exit(ancestor, 0, 0);
        prologue.extend(statements);
        if prologue != source {
            let (pos, end) = self.list_range(root, F::Statements);
            let slot = self.f.list_at(prologue, pos, end);
            self.f.tree.root = self.f.update(root, &[(F::Statements, slot)]);
        }
    }

    // ---- the visitor -------------------------------------------------------------------------

    fn node(&mut self, n: NodeId, unused: bool) -> Visited {
        let new = match self.kind(n) {
            k::STATIC_KEYWORD => return Visited::Removed,
            k::CLASS_DECLARATION => return self.class_declaration(n),
            k::CLASS_EXPRESSION => self.class_to_expression(n),
            k::PARAMETER => return self.parameter(n),
            k::FUNCTION_DECLARATION => self.function_declaration(n),
            k::ARROW_FUNCTION => self.arrow_function(n),
            k::FUNCTION_EXPRESSION => self.function_expression(n),
            k::VARIABLE_DECLARATION => return self.variable_declaration(n),
            k::IDENTIFIER => self.identifier_node(n),
            k::VARIABLE_DECLARATION_LIST => self.variable_declaration_list(n),
            k::SWITCH_STATEMENT => self.switch_statement(n),
            k::CASE_BLOCK => {
                let ancestor = self.enter(7104, 0);
                let new = self.each(n);
                self.exit(ancestor, 0, 0);
                new
            }
            k::BLOCK => {
                let ancestor = if self.facts & ITERATION_STATEMENT != 0 { self.enter(7104, ITERATION_STATEMENT_BLOCK) } else { self.enter(6976, 128) };
                let new = self.each(n);
                self.exit(ancestor, 0, 0);
                new
            }
            k::BREAK_STATEMENT | k::CONTINUE_STATEMENT => self.break_or_continue(n),
            k::LABELED_STATEMENT => return self.labeled_statement(n),
            k::DO_STATEMENT | k::WHILE_STATEMENT | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => {
                return self.iteration(n, 0);
            }
            k::EXPRESSION_STATEMENT => self.each_unused(n, F::Expression),
            k::OBJECT_LITERAL_EXPRESSION => self.object_literal(n),
            k::CATCH_CLAUSE => self.catch_clause(n),
            k::SHORTHAND_PROPERTY_ASSIGNMENT => self.shorthand(n),
            k::ARRAY_LITERAL_EXPRESSION => self.array_literal(n),
            k::CALL_EXPRESSION => self.call_expression(n),
            k::NEW_EXPRESSION => self.new_expression(n),
            k::PARENTHESIZED_EXPRESSION => {
                let child = self.child(n, F::Expression);
                let new = self.one_with(child, unused);
                self.f.update(n, &[(F::Expression, new)])
            }
            k::BINARY_EXPRESSION => self.binary_expression(n, unused),
            k::COMMA_LIST_EXPRESSION => self.comma_list(n, unused),
            k::NO_SUBSTITUTION_TEMPLATE_LITERAL => self.template_literal(n),
            k::STRING_LITERAL => {
                if self.f.tree.node(n).bits & bits::EXTENDED_UNICODE_ESCAPE != 0 {
                    let text = self.f.tree.text(n).to_vec();
                    let new = self.f.string(&text);
                    self.f.range_of(new, n);
                    new
                } else {
                    n
                }
            }
            k::NUMERIC_LITERAL => {
                // A binary or octal literal is written as the number it is.
                if self.f.tree.node(n).aux & 384 != 0 && self.pos(n) != SYNTHESIZED {
                    let text = String::from_utf16_lossy(self.f.tree.text(n));
                    let new = self.f.number(&text);
                    self.f.range_of(new, n);
                    new
                } else {
                    n
                }
            }
            k::TAGGED_TEMPLATE_EXPRESSION => self.tagged_template(n),
            k::TEMPLATE_EXPRESSION => self.template_expression(n),
            k::SPREAD_ELEMENT => {
                let child = self.child(n, F::Expression);
                self.one(child)
            }
            k::SUPER_KEYWORD => self.super_keyword(n, false),
            k::THIS_KEYWORD => self.this_keyword(n),
            k::META_PROPERTY => self.meta_property(n),
            k::METHOD_DECLARATION => self.method_declaration(n),
            k::GET_ACCESSOR | k::SET_ACCESSOR => self.accessor_declaration(n),
            k::VARIABLE_STATEMENT => return self.variable_statement_node(n),
            k::RETURN_STATEMENT => self.return_node(n),
            k::VOID_EXPRESSION => self.each_unused(n, F::Expression),
            _ => self.each(n),
        };
        Visited::One(new)
    }

    fn switch_statement(&mut self, n: NodeId) -> NodeId {
        let Some(state) = self.loops.as_mut() else { return self.each(n) };
        let saved = state.allowed_jumps;
        state.allowed_jumps |= loops::BREAK;
        let new = self.each(n);
        if let Some(state) = self.loops.as_mut() {
            state.allowed_jumps = saved;
        }
        new
    }

    fn return_node(&mut self, mut n: NodeId) -> NodeId {
        let captured = self.facts & CONSTRUCTOR_WITH_SUPER != 0 && self.child(n, F::Expression) == 0;
        if let Some(state) = self.loops.as_mut() {
            state.non_local_jumps |= loops::RETURN;
            if captured {
                n = self.return_captured_this(n);
            }
            let expression = self.child(n, F::Expression);
            let value = if expression != 0 { self.one(expression) } else { self.void_zero() };
            let name = self.f.identifier(&units("value"));
            let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, value)]);
            let properties = self.f.list(vec![property]);
            let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
            return self.return_statement(object);
        }
        if captured {
            return self.return_captured_this(n);
        }
        self.each(n)
    }

    fn return_captured_this(&mut self, original: NodeId) -> NodeId {
        let this = self.captured_this_name();
        let statement = self.return_statement(this);
        self.f.set_original(statement, original);
        statement
    }

    fn this_keyword(&mut self, n: NodeId) -> NodeId {
        self.facts |= LEXICAL_THIS;
        if self.facts & ARROW_FUNCTION != 0 && self.facts & STATIC_INITIALIZER == 0 {
            self.facts |= CAPTURED_LEXICAL_THIS;
        }
        let arrow = self.facts & ARROW_FUNCTION != 0;
        let Some(state) = self.loops.as_mut() else { return n };
        if arrow {
            state.contains_lexical_this = true;
            return n;
        }
        let id = match state.this_name {
            Some(id) => id,
            None => {
                let id = self.f.named("this", NameKind::Numbered);
                state.this_name = Some(id);
                id
            }
        };
        self.f.ordered_identifier(id)
    }

    fn identifier_node(&mut self, n: NodeId) -> NodeId {
        if self.loops.is_some() {
            let original = self.f.original(n);
            if original < self.f.parsed && self.resolver.is_arguments_local_binding(original) {
                let state = self.loops.as_mut().unwrap();
                let id = match state.arguments_name {
                    Some(id) => id,
                    None => {
                        let id = self.f.named("arguments", NameKind::Numbered);
                        state.arguments_name = Some(id);
                        id
                    }
                };
                return self.f.ordered_identifier(id);
            }
        }
        // An identifier written with `\u{…}` is written with the character.
        if self.f.tree.flags(n) & 256 != 0 {
            let text = self.f.id_text(n);
            let new = self.f.identifier(&text);
            self.f.range_of(new, n);
            self.f.set_original(new, n);
            return new;
        }
        n
    }

    // ---- functions ---------------------------------------------------------------------------

    fn parameter(&mut self, n: NodeId) -> Visited {
        if self.child(n, F::DotDotDotToken) != 0 {
            return Visited::Removed;
        }
        let name = self.child(n, F::Name);
        let new_name = if self.is_pattern(name) {
            self.generated_for(n)
        } else if self.child(n, F::Initializer) != 0 {
            name
        } else {
            return Visited::One(n);
        };
        let new = self.f.make(k::PARAMETER, &[(F::Name, new_name)]);
        self.f.range_of(new, n);
        self.f.set_original(new, n);
        Visited::One(new)
    }

    /// The defaults and the patterns of parameters, taken apart at the start of the body.
    fn default_values(&mut self, statements: &mut Vec<NodeId>, parameters: &[NodeId]) -> bool {
        let mut added = false;
        for &parameter in parameters {
            let name = self.child(parameter, F::Name);
            let initializer = self.child(parameter, F::Initializer);
            if self.child(parameter, F::DotDotDotToken) != 0 {
                continue;
            }
            if self.is_pattern(name) {
                if !self.elements_of(name).is_empty() {
                    let temporary = self.generated_for(parameter);
                    let declarations = self.flatten_binding(parameter, temporary, true, false, false);
                    let statement = self.variable_statement(declarations);
                    self.f.add_emit_flags(statement, ef::CUSTOM_PROLOGUE);
                    self.after_custom_prologue(statements, vec![statement]);
                    added = true;
                } else if initializer != 0 {
                    let temporary = self.generated_for(parameter);
                    let value = self.one(initializer);
                    let assignment = self.assign(temporary, value);
                    let statement = self.expression_statement(assignment);
                    self.f.add_emit_flags(statement, ef::CUSTOM_PROLOGUE);
                    self.after_custom_prologue(statements, vec![statement]);
                    added = true;
                }
            } else if initializer != 0 {
                let statement = self.default_value(parameter, name, initializer);
                self.after_custom_prologue(statements, vec![statement]);
                added = true;
            }
        }
        added
    }

    /// `if (name === void 0) { name = initializer; }`
    fn default_value(&mut self, parameter: NodeId, name: NodeId, initializer: NodeId) -> NodeId {
        let value = self.one(initializer);
        self.f.add_emit_flags(value, ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        let written = self.f.clone_node(name);
        self.f.range_of(written, name);
        self.f.add_emit_flags(written, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        let assignment = self.assign(written, value);
        self.f.range_of(assignment, parameter);
        self.f.add_emit_flags(assignment, ef::NO_COMMENTS);
        let statement = self.expression_statement(assignment);
        let block = self.block(vec![statement], false);
        self.f.range_of(block, parameter);
        self.f.add_emit_flags(block, ef::SINGLE_LINE | ef::NO_TRAILING_SOURCE_MAP | ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS | ef::NO_COMMENTS);
        let read = self.f.clone_node(name);
        let nothing = self.void_zero();
        let test = self.binary(read, k::EQUALS_EQUALS_EQUALS_TOKEN, nothing);
        let check = self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, block)]);
        self.start_on_new_line(check);
        self.f.range_of(check, parameter);
        self.f.add_emit_flags(
            check,
            ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS | ef::CUSTOM_PROLOGUE | ef::NO_TRAILING_SOURCE_MAP | ef::NO_COMMENTS,
        );
        check
    }

    /// `for (var _i = n; _i < arguments.length; _i++)` for a rest parameter.
    fn rest_parameter(&mut self, statements: &mut Vec<NodeId>, parameters: &[NodeId], synthesized_super: bool) -> bool {
        let Some(&parameter) = parameters.last() else { return false };
        if self.child(parameter, F::DotDotDotToken) == 0 || synthesized_super {
            return false;
        }
        let name = self.child(parameter, F::Name);
        let identifier = self.kind(name) == k::IDENTIFIER;
        let declared = if identifier {
            let clone = self.f.clone_node(name);
            self.f.range_of(clone, name);
            clone
        } else {
            self.temporary(false)
        };
        self.f.add_emit_flags(declared, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        let expression_name = if identifier { self.f.clone_node(name) } else { declared };
        let rest = parameters.len() - 1;
        let temp = self.f.loop_variable();
        let empty = self.f.list(Vec::new());
        let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, empty)]);
        let declaration = self.declaration(declared, array);
        let first = self.variable_statement(vec![declaration]);
        self.f.range_of(first, parameter);
        self.f.add_emit_flags(first, ef::CUSTOM_PROLOGUE);
        let mut added = vec![first];
        let start = self.number(rest);
        let counter = self.declaration(temp, start);
        let counter = self.declaration_list(vec![counter]);
        self.f.range_of(counter, parameter);
        let arguments = self.f.identifier(&units("arguments"));
        let length = self.member(arguments, "length");
        let condition = self.binary(temp, k::LESS_THAN_TOKEN, length);
        self.f.range_of(condition, parameter);
        let incrementor = self.f.make(k::POSTFIX_UNARY_EXPRESSION, &[(F::Operand, temp)]);
        self.f.tree.node_mut(incrementor).aux = u32::from(k::PLUS_PLUS_TOKEN);
        self.f.range_of(incrementor, parameter);
        let index = if rest == 0 {
            temp
        } else {
            let offset = self.number(rest);
            self.binary(temp, k::MINUS_TOKEN, offset)
        };
        let target = self.element(expression_name, index);
        let arguments = self.f.identifier(&units("arguments"));
        let value = self.element(arguments, temp);
        let assignment = self.assign(target, value);
        let statement = self.expression_statement(assignment);
        self.f.range_of(statement, parameter);
        self.start_on_new_line(statement);
        let body = self.block(vec![statement], false);
        let loop_ = self.f.make(k::FOR_STATEMENT, &[(F::Initializer, counter), (F::Condition, condition), (F::Incrementor, incrementor), (F::Statement, body)]);
        self.f.add_emit_flags(loop_, ef::CUSTOM_PROLOGUE);
        self.start_on_new_line(loop_);
        added.push(loop_);
        if !identifier {
            let declarations = self.flatten_binding(parameter, expression_name, true, false, false);
            let statement = self.variable_statement(declarations);
            self.f.range_of(statement, parameter);
            self.f.add_emit_flags(statement, ef::CUSTOM_PROLOGUE);
            added.push(statement);
        }
        self.after_custom_prologue(statements, added);
        true
    }

    fn capture_this_if_needed(&mut self, statements: &mut Vec<NodeId>, node: NodeId) -> bool {
        if self.facts & CAPTURED_LEXICAL_THIS != 0 && self.kind(node) != k::ARROW_FUNCTION {
            let this = self.this();
            self.capture_this(statements, node, this);
            return true;
        }
        false
    }

    /// `var _this = …;`
    fn capture_this(&mut self, statements: &mut Vec<NodeId>, node: NodeId, initializer: NodeId) {
        self.captures_this = true;
        let name = self.captured_this_name();
        let declaration = self.declaration(name, initializer);
        let statement = self.variable_statement(vec![declaration]);
        self.f.add_emit_flags(statement, ef::NO_COMMENTS | ef::CUSTOM_PROLOGUE);
        if self.pos(node) != SYNTHESIZED || self.end(node) != SYNTHESIZED {
            self.f.info(statement).source_map_range = Some((self.pos(node), self.end(node)));
        }
        self.after_custom_prologue(statements, vec![statement]);
    }

    /// `var _newTarget = …;` in a function that reads `new.target`.
    fn capture_new_target(&mut self, statements: &mut Vec<NodeId>, node: NodeId) {
        if self.facts & NEW_TARGET == 0 {
            return;
        }
        let value = match self.kind(node) {
            k::ARROW_FUNCTION => return,
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => self.void_zero(),
            k::CONSTRUCTOR => {
                let this = self.actual_this();
                self.member(this, "constructor")
            }
            _ => {
                let first = self.actual_this();
                let second = self.actual_this();
                let name = self.local_name(node);
                let instance = self.binary(second, k::INSTANCE_OF_KEYWORD, name);
                let condition = self.binary(first, k::AMPERSAND_AMPERSAND_TOKEN, instance);
                let third = self.actual_this();
                let constructor = self.member(third, "constructor");
                let nothing = self.void_zero();
                self.conditional(condition, constructor, nothing)
            }
        };
        let name = self.new_target();
        let declaration = self.declaration(name, value);
        let statement = self.variable_statement(vec![declaration]);
        self.f.add_emit_flags(statement, ef::NO_COMMENTS | ef::CUSTOM_PROLOGUE);
        self.after_custom_prologue(statements, vec![statement]);
    }

    fn arrow_function(&mut self, n: NodeId) -> NodeId {
        if self.contains_lexical_this(n) && self.facts & STATIC_INITIALIZER == 0 {
            self.facts |= CAPTURED_LEXICAL_THIS;
        }
        let saved = self.loops.take();
        let ancestor = self.enter(15232, FUNCTION | ARROW_FUNCTION);
        self.hoisted.push(Vec::new());
        let parameters = self.visit_slot(n, F::Parameters);
        let body = self.function_body(n);
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::Parameters, parameters), (F::Body, body)]);
        self.f.range_of(function, n);
        self.f.set_original(function, n);
        self.f.add_emit_flags(function, ef::CAPTURES_THIS);
        self.exit(ancestor, 0, 0);
        self.loops = saved;
        function
    }

    fn function_expression(&mut self, n: NodeId) -> NodeId {
        let ancestor = if self.f.emit_flags(n) & ef::ASYNC_FUNCTION_BODY != 0 {
            self.enter(32662, FUNCTION | ASYNC_FUNCTION_BODY | TOP_LEVEL)
        } else {
            self.enter(32670, FUNCTION | TOP_LEVEL)
        };
        let saved = self.loops.take();
        self.hoisted.push(Vec::new());
        let parameters = self.visit_slot(n, F::Parameters);
        let body = self.function_body(n);
        let name = if self.facts & NEW_TARGET != 0 { self.local_name(n) } else { self.child(n, F::Name) };
        self.exit(ancestor, 229376, 0);
        self.loops = saved;
        self.f.update(n, &[(F::Name, name), (F::Parameters, parameters), (F::Body, body)])
    }

    fn function_declaration(&mut self, n: NodeId) -> NodeId {
        let saved = self.loops.take();
        let ancestor = self.enter(32670, FUNCTION | TOP_LEVEL);
        self.hoisted.push(Vec::new());
        let parameters = self.visit_slot(n, F::Parameters);
        let body = self.function_body(n);
        let name = if self.facts & NEW_TARGET != 0 { self.local_name(n) } else { self.child(n, F::Name) };
        self.exit(ancestor, 229376, 0);
        self.loops = saved;
        let modifiers = self.visit_slot(n, F::Modifiers);
        self.f.update(n, &[(F::Modifiers, modifiers), (F::Name, name), (F::Parameters, parameters), (F::Body, body)])
    }

    /// `transformFunctionLikeToExpression`
    fn to_function_expression(&mut self, n: NodeId, location: Option<(u32, u32)>, mut name: NodeId, container: NodeId) -> NodeId {
        let saved = self.loops.take();
        let of_class = container != 0 && matches!(self.kind(container), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) && !self.has_modifier(n, k::STATIC_KEYWORD);
        let ancestor = self.enter(32670, FUNCTION | TOP_LEVEL | if of_class { NON_STATIC_CLASS_ELEMENT } else { 0 });
        self.hoisted.push(Vec::new());
        let parameters = self.visit_slot(n, F::Parameters);
        let body = self.function_body(n);
        if self.facts & NEW_TARGET != 0 && name == 0 && matches!(self.kind(n), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION) {
            name = self.generated_for(n);
        }
        self.exit(ancestor, 229376, 0);
        self.loops = saved;
        let asterisk = self.child(n, F::AsteriskToken);
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::AsteriskToken, asterisk), (F::Name, name), (F::Parameters, parameters), (F::Body, body)]);
        if let Some((pos, end)) = location {
            self.f.set_range(function, pos, end);
        }
        self.f.set_original(function, n);
        function
    }

    /// `transformFunctionBody`, whose variables the caller has started to collect.
    fn function_body(&mut self, n: NodeId) -> NodeId {
        let mut multi_line = false;
        let mut single_line = false;
        let body = self.child(n, F::Body);
        let is_block = self.kind(body) == k::BLOCK;
        let mut prologue = Vec::new();
        let mut statements = Vec::new();
        let source = if is_block { self.elements(body, F::Statements) } else { Vec::new() };
        let parameters = self.elements(n, F::Parameters);
        let mut at = 0;
        if is_block {
            at = self.copy_directives(&source, &mut prologue);
            at = self.copy_custom_prologue(&source, &mut statements, at, |t, s| t.is_custom_prologue(s) && t.f.tree.kind(s) == k::FUNCTION_DECLARATION);
            at = self.copy_custom_prologue(&source, &mut statements, at, |t, s| t.is_hoisted_variable_statement(s));
        }
        multi_line |= self.default_values(&mut statements, &parameters);
        multi_line |= self.rest_parameter(&mut statements, &parameters, false);
        let location;
        let mut close = None;
        if is_block {
            at = self.copy_custom_prologue(&source, &mut statements, at, |_, _| true);
            location = self.list_range(body, F::Statements);
            statements.extend(self.visit_all(&source[at..]));
            if !multi_line && self.f.tree.node(body).bits & bits::MULTI_LINE != 0 {
                multi_line = true;
            }
        } else {
            let end = self.end(body);
            location = (self.pos(body) as i32, -1);
            let arrow = self.child(n, F::EqualsGreaterThanToken);
            if arrow != 0 && self.pos(arrow) != SYNTHESIZED && self.pos(body) != SYNTHESIZED {
                if self.same_line(self.end(arrow), self.pos(body)) {
                    single_line = true;
                } else {
                    multi_line = true;
                }
            }
            let expression = self.one(body);
            let statement = self.return_statement(expression);
            self.f.range_of(statement, body);
            self.f.add_emit_flags(statement, ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS | ef::NO_TRAILING_SOURCE_MAP | ef::NO_TRAILING_COMMENTS);
            statements.push(statement);
            close = Some((self.pos(body), end));
        }
        let names = self.hoisted.pop().unwrap_or_default();
        self.merge_lexical(&mut prologue, names);
        self.capture_new_target(&mut prologue, n);
        self.capture_this_if_needed(&mut prologue, n);
        if !prologue.is_empty() {
            multi_line = true;
        }
        prologue.extend(statements);
        if is_block && prologue == source {
            return body;
        }
        let list = self.f.list_at(prologue, location.0, location.1);
        let block = self.block_of(list, multi_line);
        self.f.range_of(block, body);
        if !multi_line && single_line {
            self.f.add_emit_flags(block, ef::SINGLE_LINE);
        }
        if let Some(range) = close {
            self.f.info(block).close_brace_range = Some(range);
        }
        self.f.set_original(block, body);
        block
    }

    /// Whether the node that starts after `pos` starts on the line that `end` is on.
    fn same_line(&self, end: u32, pos: u32) -> bool {
        let start = skip_trivia(self.text, pos as usize);
        !self.text[(end as usize).min(start)..start].iter().any(|&c| matches!(c, 10 | 13 | 0x2028 | 0x2029))
    }

    fn method_declaration(&mut self, n: NodeId) -> NodeId {
        let location = (SYNTHESIZED, self.end(n));
        let function = self.to_function_expression(n, Some(location), 0, 0);
        self.f.add_emit_flags(function, ef::NO_LEADING_COMMENTS);
        let name = self.child(n, F::Name);
        let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, function)]);
        self.f.range_of(property, n);
        property
    }

    fn accessor_declaration(&mut self, n: NodeId) -> NodeId {
        let saved = self.loops.take();
        let ancestor = self.enter(32670, FUNCTION | TOP_LEVEL);
        self.hoisted.push(Vec::new());
        let parameters = self.visit_slot(n, F::Parameters);
        let body = self.function_body(n);
        let new = self.f.update(n, &[(F::Parameters, parameters), (F::Body, body)]);
        self.exit(ancestor, 229376, 0);
        self.loops = saved;
        new
    }

    // ---- expressions -------------------------------------------------------------------------

    fn binary_expression(&mut self, n: NodeId, unused: bool) -> NodeId {
        let operator = self.kind(self.child(n, F::OperatorToken));
        let left = self.child(n, F::Left);
        if operator == k::EQUALS_TOKEN && matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
            return self.flatten_assignment(n, true, !unused);
        }
        if operator == k::COMMA_TOKEN {
            let right = self.child(n, F::Right);
            let left = self.one_with(left, true);
            let right = self.one_with(right, unused);
            return self.f.update(n, &[(F::Left, left), (F::Right, right)]);
        }
        self.each(n)
    }

    fn comma_list(&mut self, n: NodeId, unused: bool) -> NodeId {
        let elements = self.elements(n, F::Elements);
        let count = elements.len();
        let mut out = Vec::with_capacity(count);
        for (i, &element) in elements.iter().enumerate() {
            out.push(self.one_with(element, unused || i + 1 < count));
        }
        if out == elements {
            return n;
        }
        let (pos, end) = self.list_range(n, F::Elements);
        let slot = self.f.list_at(out, pos, end);
        self.f.update(n, &[(F::Elements, slot)])
    }

    fn template_literal(&mut self, n: NodeId) -> NodeId {
        let text = self.f.tree.text(n).to_vec();
        let new = self.f.string(&text);
        self.f.range_of(new, n);
        new
    }

    fn template_expression(&mut self, n: NodeId) -> NodeId {
        let head = self.child(n, F::Head);
        let text = self.f.tree.text(head).to_vec();
        let mut expression = self.f.string(&text);
        for span in self.elements(n, F::TemplateSpans) {
            let value = self.child(span, F::Expression);
            let mut arguments = vec![self.one(value)];
            let literal = self.child(span, F::Literal);
            let text = self.f.tree.text(literal).to_vec();
            if !text.is_empty() {
                arguments.push(self.f.string(&text));
            }
            expression = self.method(expression, "concat", arguments);
        }
        self.f.range_of(expression, n);
        expression
    }

    fn tagged_template(&mut self, n: NodeId) -> NodeId {
        let tag = self.child(n, F::Tag);
        let tag = self.one(tag);
        let template = self.child(n, F::Template);
        let mut arguments = vec![0];
        let mut parts = Vec::new();
        if self.kind(template) == k::NO_SUBSTITUTION_TEMPLATE_LITERAL {
            parts.push(template);
        } else {
            parts.push(self.child(template, F::Head));
            for span in self.elements(template, F::TemplateSpans) {
                parts.push(self.child(span, F::Literal));
                let value = self.child(span, F::Expression);
                arguments.push(self.one(value));
            }
        }
        let mut cooked = Vec::new();
        let mut raw = Vec::new();
        for part in parts {
            cooked.push(if self.f.tree.node(part).aux & 26656 != 0 {
                self.void_zero()
            } else {
                let text = self.f.tree.text(part).to_vec();
                self.f.string(&text)
            });
            raw.push(self.raw_literal(part));
        }
        let cooked = self.f.list(cooked);
        let cooked = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, cooked)]);
        let raw = self.f.list(raw);
        let raw = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, raw)]);
        self.f.helper(helpers::MAKE_TEMPLATE_OBJECT_PRIORITY, helpers::MAKE_TEMPLATE_OBJECT);
        let callee = self.f.helper_name("__makeTemplateObject");
        let made = self.call(callee, vec![cooked, raw]);
        arguments[0] = if self.f.tree.external_module_indicator != 0 {
            let id = self.unique("templateObject");
            let declared = self.named(id);
            let declaration = self.declaration(declared, 0);
            self.templates.push(declaration);
            let read = self.named(id);
            let written = self.named(id);
            let assignment = self.assign(written, made);
            self.binary(read, k::BAR_BAR_TOKEN, assignment)
        } else {
            made
        };
        self.call(tag, arguments)
    }

    fn raw_literal(&mut self, n: NodeId) -> NodeId {
        let node = self.f.tree.node(n);
        let text = if node.raw != 0 {
            self.f.tree.atoms.get(node.raw).to_vec()
        } else {
            let start = skip_trivia(self.text, node.pos as usize);
            let last = matches!(node.kind, k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_TAIL);
            let end = node.end as usize - if last { 1 } else { 2 };
            self.text.get(start + 1..end).map(<[u16]>::to_vec).unwrap_or_default()
        };
        let mut out = Vec::with_capacity(text.len());
        let mut i = 0;
        while i < text.len() {
            if text[i] == 13 {
                out.push(10);
                if text.get(i + 1) == Some(&10) {
                    i += 1;
                }
            } else {
                out.push(text[i]);
            }
            i += 1;
        }
        let new = self.f.string(&out);
        self.f.range_of(new, n);
        new
    }

    fn super_keyword(&mut self, n: NodeId, of_call: bool) -> NodeId {
        let name = self.super_name();
        let expression = if self.facts & NON_STATIC_CLASS_ELEMENT != 0 && !of_call {
            self.f.set_original(name, n);
            self.member(name, "prototype")
        } else {
            name
        };
        self.f.set_original(expression, n);
        let range = (self.pos(n), self.end(n));
        if range != (SYNTHESIZED, SYNTHESIZED) {
            let info = self.f.info(expression);
            info.comment_range = Some(range);
            info.source_map_range = Some(range);
        }
        expression
    }

    fn meta_property(&mut self, n: NodeId) -> NodeId {
        let name = self.child(n, F::Name);
        if self.f.tree.node(n).aux == u32::from(k::NEW_KEYWORD) && self.f.tree.text(name) == units("target").as_slice() {
            self.facts |= NEW_TARGET;
            return self.new_target();
        }
        n
    }

    fn object_literal(&mut self, n: NodeId) -> NodeId {
        let properties = self.elements(n, F::Properties);
        let mut initial = None;
        let mut computed = false;
        for (i, &property) in properties.iter().enumerate() {
            let yields = self.facts & ASYNC_FUNCTION_BODY != 0 && self.contains_yield(property);
            if !yields {
                let name = self.child(property, F::Name);
                computed = name != 0 && self.kind(name) == k::COMPUTED_PROPERTY_NAME;
            }
            if yields || computed {
                initial = Some(i);
                break;
            }
        }
        let Some(initial) = initial else { return self.each(n) };
        let multi_line = self.f.tree.node(n).bits & bits::MULTI_LINE != 0;
        let temp = self.temporary(true);
        let kept = self.visit_all(&properties[..initial]);
        let kept = self.f.list(kept);
        let literal = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, kept)]);
        if multi_line {
            self.f.tree.node_mut(literal).bits |= bits::MULTI_LINE;
        }
        if computed {
            self.f.add_emit_flags(literal, ef::INDENTED);
        }
        let assignment = self.assign(temp, literal);
        if multi_line {
            self.start_on_new_line(assignment);
        }
        let mut expressions = vec![assignment];
        for i in initial..properties.len() {
            let property = properties[i];
            match self.kind(property) {
                k::GET_ACCESSOR | k::SET_ACCESSOR => {
                    let accessors = self.accessors(&properties, property);
                    if property == accessors.first {
                        expressions.push(self.accessors_to_expression(temp, &accessors, n, multi_line));
                    }
                }
                k::METHOD_DECLARATION => {
                    let name = self.child(property, F::Name);
                    let name = self.one(name);
                    let target = self.member_access(temp, name, None);
                    let location = (self.pos(property), self.end(property));
                    let function = self.to_function_expression(property, Some(location), 0, n);
                    let expression = self.assign(target, function);
                    self.f.range_of(expression, property);
                    if multi_line {
                        self.start_on_new_line(expression);
                    }
                    expressions.push(expression);
                }
                k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                    let written = self.child(property, F::Name);
                    let name = self.one(written);
                    let target = self.member_access(temp, name, None);
                    let value = if self.kind(property) == k::PROPERTY_ASSIGNMENT {
                        let value = self.child(property, F::Initializer);
                        self.one(value)
                    } else {
                        self.f.clone_node(written)
                    };
                    let expression = self.assign(target, value);
                    self.f.range_of(expression, property);
                    if multi_line {
                        self.start_on_new_line(expression);
                    }
                    expressions.push(expression);
                }
                _ => {}
            }
        }
        if multi_line {
            self.start_on_new_line(temp);
        }
        expressions.push(temp);
        self.inline_all(expressions)
    }

    /// `createMemberAccessForPropertyName`
    fn member_access(&mut self, target: NodeId, name: NodeId, location: Option<(u32, u32)>) -> NodeId {
        match self.kind(name) {
            k::COMPUTED_PROPERTY_NAME => {
                let expression = self.child(name, F::Expression);
                let access = self.element(target, expression);
                if let Some((pos, end)) = location {
                    self.f.set_range(access, pos, end);
                }
                access
            }
            kind => {
                let access = if matches!(kind, k::IDENTIFIER | k::PRIVATE_IDENTIFIER) { self.property(target, name) } else { self.element(target, name) };
                self.f.range_of(access, name);
                self.f.add_emit_flags(access, ef::NO_NESTED_SOURCE_MAPS);
                access
            }
        }
    }

    fn catch_clause(&mut self, n: NodeId) -> NodeId {
        let ancestor = self.enter(7104, 0);
        let declaration = self.child(n, F::VariableDeclaration);
        let pattern = declaration != 0 && {
            let name = self.child(declaration, F::Name);
            self.is_pattern(name)
        };
        let new = if pattern {
            let temp = self.temporary(false);
            let new_declaration = self.declaration(temp, 0);
            self.f.range_of(new_declaration, declaration);
            let declarations = self.flatten_binding(declaration, temp, true, false, false);
            let list = self.declaration_list(declarations);
            self.f.range_of(list, declaration);
            let destructure = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
            let block = self.child(n, F::Block);
            let mut statements = vec![destructure];
            let source = self.elements(block, F::Statements);
            statements.extend(self.visit_all(&source));
            let slot = self.f.list(statements);
            let block = self.f.update(block, &[(F::Statements, slot)]);
            self.f.update(n, &[(F::VariableDeclaration, new_declaration), (F::Block, block)])
        } else {
            self.each(n)
        };
        self.exit(ancestor, 0, 0);
        new
    }

    fn shorthand(&mut self, n: NodeId) -> NodeId {
        let name = self.child(n, F::Name);
        let clone = self.f.clone_node(name);
        let value = self.identifier_node(clone);
        let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, value)]);
        self.f.range_of(property, n);
        property
    }

    fn is_spread(&self, n: NodeId) -> bool {
        self.f.tree.kind(n) == k::SPREAD_ELEMENT
    }

    fn array_literal(&mut self, n: NodeId) -> NodeId {
        let elements = self.elements(n, F::Elements);
        if !elements.iter().any(|&e| self.is_spread(e)) {
            return self.each(n);
        }
        let multi_line = self.f.tree.node(n).bits & bits::MULTI_LINE != 0;
        let trailing = self.f.tree.list(n, F::Elements).is_some_and(|l| l.has_trailing_comma);
        self.spread_elements(&elements, false, multi_line, trailing)
    }

    fn is_packed_array(&self, n: NodeId) -> bool {
        self.f.tree.kind(n) == k::ARRAY_LITERAL_EXPRESSION && self.f.tree.elements(n, F::Elements).iter().all(|&e| self.f.tree.kind(e) != k::OMITTED_EXPRESSION)
    }

    fn is_call_to_helper(&self, n: NodeId, name: &str) -> bool {
        self.f.tree.kind(n) == k::CALL_EXPRESSION && {
            let callee = self.f.tree.child(n, F::Expression);
            self.f.helper_references.contains(&callee) && self.f.tree.text(callee) == units(name).as_slice()
        }
    }

    /// `transformAndSpreadElements`
    fn spread_elements(&mut self, elements: &[NodeId], arguments: bool, multi_line: bool, trailing_comma: bool) -> NodeId {
        // Each segment: 0 for an array of its own, 1 for a spread, 2 for a spread of an array.
        let mut segments: Vec<(u8, NodeId)> = Vec::new();
        let mut i = 0;
        while i < elements.len() {
            if self.is_spread(elements[i]) {
                let child = self.child(elements[i], F::Expression);
                let mut expression = self.one(child);
                let read = self.is_call_to_helper(expression, "__read");
                let mut kind = if read || self.is_packed_array(expression) { 2 } else { 1 };
                if self.options.downlevel_iteration && kind == 1 && self.kind(expression) != k::ARRAY_LITERAL_EXPRESSION && !read {
                    expression = self.helper(helpers::READ, "__read", vec![expression]);
                    kind = 2;
                }
                segments.push((kind, expression));
                i += 1;
            } else {
                let start = i;
                while i < elements.len() && !self.is_spread(elements[i]) {
                    i += 1;
                }
                let visited = self.visit_all(&elements[start..i]);
                let list = self.f.tree.add_list(ferroedit_ts_syntax::ast::NodeList {
                    pos: -1,
                    end: -1,
                    has_trailing_comma: trailing_comma && i == elements.len(),
                    is_missing: false,
                    nodes: visited,
                });
                let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, list)]);
                if multi_line {
                    self.f.tree.node_mut(array).bits |= bits::MULTI_LINE;
                }
                segments.push((0, array));
            }
        }
        if segments.len() == 1 {
            let (_, first) = segments[0];
            if arguments && !self.options.downlevel_iteration || self.is_packed_array(first) || self.is_call_to_helper(first, "__spreadArray") {
                return first;
            }
        }
        let spread_first = segments[0].0 != 0;
        let mut expression = if spread_first {
            let empty = self.f.list(Vec::new());
            self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, empty)])
        } else {
            segments[0].1
        };
        for &(kind, segment) in &segments[usize::from(!spread_first)..] {
            let pack = self.keyword(if kind == 1 && !arguments { k::TRUE_KEYWORD } else { k::FALSE_KEYWORD });
            expression = self.helper(helpers::SPREAD_ARRAY, "__spreadArray", vec![expression, segment, pack]);
        }
        expression
    }

    fn skip_outer(&self, mut n: NodeId) -> NodeId {
        while matches!(self.f.tree.kind(n), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            n = self.f.tree.child(n, F::Expression);
        }
        n
    }

    fn is_super_property(&self, n: NodeId) -> bool {
        matches!(self.f.tree.kind(n), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
            && self.f.tree.kind(self.f.tree.child(n, F::Expression)) == k::SUPER_KEYWORD
    }

    /// `createCallBinding`: what is called, and what is `this` in the call.
    fn call_binding(&mut self, expression: NodeId) -> (NodeId, NodeId) {
        let callee = self.skip_outer(expression);
        if self.is_super_property(callee) || self.kind(callee) == k::SUPER_KEYWORD {
            let this = self.this();
            return (callee, this);
        }
        if self.f.helper_references.contains(&callee) {
            let nothing = self.void_zero();
            return (callee, nothing);
        }
        if matches!(self.kind(callee), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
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
                return (callee, object);
            }
            let this = self.temporary(true);
            let assignment = self.assign(this, object);
            self.f.range_of(assignment, object);
            let target = if self.kind(callee) == k::PROPERTY_ACCESS_EXPRESSION {
                let name = self.child(callee, F::Name);
                self.property(assignment, name)
            } else {
                let argument = self.child(callee, F::ArgumentExpression);
                self.element(assignment, argument)
            };
            self.f.range_of(target, callee);
            return (target, this);
        }
        let nothing = self.void_zero();
        (expression, nothing)
    }

    /// A callee, where `super` is the class extended rather than its prototype.
    fn callee(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) == k::SUPER_KEYWORD {
            self.super_keyword(n, true)
        } else {
            self.one(n)
        }
    }

    fn call_expression(&mut self, n: NodeId) -> NodeId {
        if self.f.is_class_wrapper(n) {
            return self.class_wrapper(n);
        }
        let callee = self.child(n, F::Expression);
        let inner = self.skip_outer(callee);
        let arguments = self.elements(n, F::Arguments);
        if self.kind(inner) == k::SUPER_KEYWORD || self.is_super_property(inner) || arguments.iter().any(|&a| self.is_spread(a)) {
            return self.call_with_captured_this(n);
        }
        let new_callee = self.callee(callee);
        let new_arguments = self.visit_slot(n, F::Arguments);
        self.f.update(n, &[(F::Expression, new_callee), (F::Arguments, new_arguments), (F::TypeArguments, 0)])
    }

    fn call_with_captured_this(&mut self, n: NodeId) -> NodeId {
        let callee = self.child(n, F::Expression);
        let arguments = self.elements(n, F::Arguments);
        let spread = arguments.iter().any(|&a| self.is_spread(a));
        let is_super = self.kind(callee) == k::SUPER_KEYWORD;
        let (target, mut this) = self.call_binding(callee);
        if let Some(&alias) = self.f.static_this.get(&n).or_else(|| self.f.static_this.get(&self.f.original(n))) {
            this = alias;
        }
        if is_super {
            self.f.add_emit_flags(this, ef::NO_SUBSTITUTION);
        }
        let target = self.callee(target);
        // (The compiler only visits a `this` inside a loop that became a function.)
        let this = if is_super || self.kind(this) == k::THIS_KEYWORD && self.loops.is_none() { this } else { self.one(this) };
        let mut call = if spread {
            let arguments = self.spread_elements(&arguments, true, false, false);
            self.method(target, "apply", vec![this, arguments])
        } else {
            let mut all = vec![this];
            all.extend(self.visit_all(&arguments));
            let call = self.method(target, "call", all);
            self.f.range_of(call, n);
            call
        };
        if is_super {
            let this = self.actual_this();
            let initializer = self.binary(call, k::BAR_BAR_TOKEN, this);
            let captured = self.captured_this_name();
            call = self.assign(captured, initializer);
        }
        self.f.set_original(call, n);
        call
    }

    fn new_expression(&mut self, n: NodeId) -> NodeId {
        let arguments = self.elements(n, F::Arguments);
        if !arguments.iter().any(|&a| self.is_spread(a)) {
            return self.each(n);
        }
        let expression = self.child(n, F::Expression);
        let bind = self.member(expression, "bind");
        let (target, this) = self.call_binding(bind);
        let target = self.one(target);
        let mut all = vec![self.void_zero()];
        all.extend(arguments);
        let spread = self.spread_elements(&all, true, false, false);
        let applied = self.method(target, "apply", vec![this, spread]);
        let empty = self.f.list(Vec::new());
        self.f.make(k::NEW_EXPRESSION, &[(F::Expression, applied), (F::Arguments, empty)])
    }

    // ---- variables ---------------------------------------------------------------------------

    fn variable_statement_node(&mut self, n: NodeId) -> Visited {
        let exported = if self.has_modifier(n, k::EXPORT_KEYWORD) { EXPORTED_VARIABLE_STATEMENT } else { 0 };
        let ancestor = self.enter(0, exported);
        let list = self.child(n, F::DeclarationList);
        let wrapper = {
            let declarations = self.f.tree.elements(list, F::Declarations);
            declarations.len() == 1 && {
                let initializer = self.f.tree.child(declarations[0], F::Initializer);
                initializer != 0 && self.f.is_class_wrapper(initializer)
            }
        };
        let result = if self.loops.is_some() && self.f.tree.flags(list) & flags::BLOCK_SCOPED == 0 && !wrapper {
            let mut assignments = Vec::new();
            for declaration in self.elements(list, F::Declarations) {
                let name = self.child(declaration, F::Name);
                self.hoist_in_loop(name);
                let initializer = self.child(declaration, F::Initializer);
                if initializer != 0 {
                    let assignment = if self.is_pattern(name) {
                        let assignments = self.flatten_declaration(declaration);
                        self.inline_all(assignments)
                    } else {
                        let value = self.one(initializer);
                        let assignment = self.assign(name, value);
                        self.f.range_of(assignment, declaration);
                        assignment
                    };
                    assignments.push(assignment);
                }
            }
            if assignments.is_empty() {
                Visited::Removed
            } else {
                let expression = self.inline_all(assignments);
                let statement = self.expression_statement(expression);
                self.f.range_of(statement, n);
                Visited::One(statement)
            }
        } else {
            Visited::One(self.each(n))
        };
        self.exit(ancestor, 0, 0);
        result
    }

    fn variable_declaration_list(&mut self, n: NodeId) -> NodeId {
        let node_flags = self.f.tree.flags(n);
        let declarations = self.elements(n, F::Declarations);
        let patterns = declarations.iter().any(|&d| {
            let name = self.child(d, F::Name);
            self.is_pattern(name)
        });
        let block_scoped = node_flags & flags::BLOCK_SCOPED != 0;
        if !block_scoped && !patterns {
            return self.each(n);
        }
        if block_scoped {
            self.renames = true;
        }
        let is_let = node_flags & flags::LET != 0;
        let mut out = Vec::new();
        for &declaration in &declarations {
            let visited = if is_let { self.let_declaration(declaration) } else { self.variable_declaration(declaration) };
            match visited {
                Visited::One(e) => out.push(e),
                Visited::Many(e) => out.extend(e),
                Visited::Removed => {}
            }
        }
        let first = self.child(declarations[0], F::Name);
        let last = self.child(declarations[declarations.len() - 1], F::Name);
        let union = patterns && (self.is_pattern(first) || self.is_pattern(last));
        let (pos, end) = out.iter().fold((SYNTHESIZED, SYNTHESIZED), |(pos, end), &d| {
            let (a, b) = (self.pos(d), self.end(d));
            let pos = if pos == SYNTHESIZED { a } else if a == SYNTHESIZED { pos } else { pos.min(a) };
            let end = if end == SYNTHESIZED { b } else if b == SYNTHESIZED { end } else { end.max(b) };
            (pos, end)
        });
        let slot = self.f.list(out);
        let new = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, slot)]);
        self.f.set_original(new, n);
        self.f.range_of(new, n);
        if self.pos(n) != SYNTHESIZED {
            let range = (self.pos(n), self.end(n));
            self.f.info(new).comment_range = Some(range);
        }
        if union {
            self.f.info(new).source_map_range = Some((pos, end));
        }
        new
    }

    fn let_declaration(&mut self, n: NodeId) -> Visited {
        let name = self.child(n, F::Name);
        if self.is_pattern(name) {
            return self.variable_declaration(n);
        }
        if self.child(n, F::Initializer) == 0 && self.needs_explicit_initializer(n) {
            let nothing = self.void_zero();
            return Visited::One(self.f.update(n, &[(F::Initializer, nothing)]));
        }
        Visited::One(self.each(n))
    }

    /// `shouldEmitExplicitInitializerForLetDeclaration`: a `var` in a loop keeps its value
    /// from one turn to the next, which a `let` without an initializer does not.
    fn needs_explicit_initializer(&mut self, n: NodeId) -> bool {
        let original = self.f.original(n);
        if original >= self.f.parsed {
            return false;
        }
        let captured = self.resolver.has_node_check_flag(original, 16384);
        let in_loop = self.resolver.has_node_check_flag(original, 32768);
        let top_level = self.facts & TOP_LEVEL != 0 || captured && in_loop && self.facts & ITERATION_STATEMENT_BLOCK != 0;
        !top_level
            && self.facts & FOR_IN_OR_OF_STATEMENT == 0
            && (!self.resolver.is_declaration_with_colliding_name(original) || in_loop && !captured && self.facts & (FOR_STATEMENT | FOR_IN_OR_OF_STATEMENT) == 0)
    }

    fn variable_declaration(&mut self, n: NodeId) -> Visited {
        let ancestor = self.enter(EXPORTED_VARIABLE_STATEMENT, 0);
        let name = self.child(n, F::Name);
        let result = if self.is_pattern(name) {
            let hoist = ancestor & EXPORTED_VARIABLE_STATEMENT != 0;
            Visited::Many(self.flatten_binding(n, 0, true, hoist, false))
        } else {
            Visited::One(self.each(n))
        };
        self.exit(ancestor, 0, 0);
        result
    }
}
