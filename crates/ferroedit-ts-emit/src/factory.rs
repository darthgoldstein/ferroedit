//! The node factory of the transforms: made nodes, updated copies, and the parentheses the
//! compiler's factory puts around them.

use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::ast::{flags, NodeId, NodeList, Tree, LIST_BIT};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::{slots, F};

use crate::node::{EmitNode, EmitNodes, SYNTHESIZED};
use crate::paren::{needs_parentheses, takes_range, Paren};

/// How a generated name is picked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// `base_1`, `base_2`, … each once in the file.
    Numbered,
    /// `base` wherever the source does not use it (`FileLevel | Optimistic`).
    OfTheFile,
    /// `base`, or the next free `base_1`, within its function (`Optimistic |
    /// ReservedInNestedScopes`).
    OfTheScope,
    /// The name of another generated name, numbered again (`getGeneratedNameForNode` of a
    /// generated name).
    Again(usize),
}

/// What a visitor makes of a node.
pub enum Visited {
    Removed,
    One(NodeId),
    Many(Vec<NodeId>),
}

pub struct Factory {
    pub tree: Tree,
    pub nodes: EmitNodes,
    /// Nodes below this number are the parsed ones.
    pub parsed: NodeId,
    /// The helpers asked for, with the priority each is written by. Those without one stand
    /// in the order the compiler asks for them, which where one of its traversals is several
    /// passes here is the order of the places in the source that ask.
    pub helpers: Vec<(u8, u32, &'static str)>,
    /// The identifiers made by [`Factory::helper_name`].
    pub helper_references: Vec<NodeId>,
    /// The helpers that the module transforms ask for once they have looked for what to
    /// import: these alone do not make a file import any.
    pub late_helpers: HashSet<&'static str>,
    /// Whether the file imports its helpers, which it then does not define.
    pub external_helpers: bool,
    /// The helpers a function body defines ahead of its statements.
    pub block_helpers: HashMap<NodeId, String>,
    /// The body a System module is wrapped in, which the file's helpers are written in.
    pub module_body: NodeId,
    /// Names that a transform copied from a declaration, which are not the local names of an
    /// `enum` or namespace.
    pub plain_names: HashSet<NodeId>,
    /// The `base_1` names that are given out in the order the emitter meets their declarations:
    /// the base of each, and the identifiers that write it.
    ordered_names: Vec<(Vec<u16>, NameKind, Vec<NodeId>)>,
    ordered_of: HashMap<NodeId, usize>,
    chosen_names: HashMap<usize, u32>,
    /// The names given out for the whole file, which may be given again.
    file_names: HashSet<Vec<u16>>,
    /// The private names that decorators chose for what an `accessor` member holds, by the
    /// parsed member.
    pub accessor_storage: HashMap<NodeId, Vec<u16>>,
    /// Names made by the transforms that refer to something declared, and where they are made.
    pub reference_locations: HashMap<NodeId, NodeId>,
    /// The identifiers that stand for an import the JSX transform added, with its specifier.
    pub generated_imports: HashMap<NodeId, NodeId>,
    /// The assignments of `enum` and namespace objects that are also exports.
    pub exported_locals: HashMap<NodeId, Vec<NodeId>>,
    /// The hoisted `var` statements, which stay with the prologue.
    /// Copies of temporaries, which are written with the same names.
    temporary_copies: HashMap<NodeId, NodeId>,
    pub custom_prologue: HashSet<NodeId>,
    /// Functions whose temporaries carry on from the ones around them.
    pub reuse_temporaries: HashSet<NodeId>,
    /// What a `this` that is yet to be made stands for, for what a static initializer holds: the
    /// generator function of an `async` arrow, or a call of a `super` method.
    pub static_this: HashMap<NodeId, NodeId>,
    temporaries: HashSet<NodeId>,
    /// The temporaries that count a loop, which are named `_i` where that is free.
    loop_temporaries: HashSet<NodeId>,
    temporary_names: HashSet<Vec<u16>>,
    /// Names made from a base, such as `x_1`, given out in print order.
    unique_bases: HashMap<NodeId, Vec<u16>>,
    /// The variables of private names (`_C_x`), with what follows their number, given out in
    /// print order.
    private_variables: HashMap<NodeId, (String, String)>,
    /// The names given to anonymous `export default` classes.
    default_names: HashMap<NodeId, Vec<u16>>,
    /// The `_1` names taken so far.
    pub generated: HashSet<Vec<u16>>,
    /// Temporaries that the functions inside their own must not reuse.
    pub reserved: HashSet<NodeId>,
    reserved_names: Vec<Vec<u16>>,
}

/// A transform: its factory and what it does with a node.
pub trait Visitor {
    fn factory(&mut self) -> &mut Factory;
    fn visit(&mut self, node: NodeId) -> Visited;
}

/// `visitNodes`: the list with each node visited, the same slot where nothing changed.
pub fn visit_list<V: Visitor + ?Sized>(v: &mut V, slot: u32, mut visit: impl FnMut(&mut V, NodeId) -> Visited) -> u32 {
    if slot & LIST_BIT == 0 {
        return slot;
    }
    let list = v.factory().tree.list_of(slot).clone();
    let mut nodes = Vec::with_capacity(list.nodes.len());
    let mut changed = false;
    for &node in &list.nodes {
        match visit(v, node) {
            Visited::Removed => changed = true,
            Visited::One(new) => {
                changed |= new != node;
                nodes.push(new);
            }
            Visited::Many(new) => {
                changed = true;
                nodes.extend(new);
            }
        }
    }
    if !changed {
        return slot;
    }
    v.factory().tree.add_list(NodeList { nodes, ..list })
}

/// `visitEachChild`
pub fn visit_each_child<V: Visitor + ?Sized>(v: &mut V, node: NodeId) -> NodeId {
    let factory = v.factory();
    let fields = slots(factory.tree.kind(node));
    let values = factory.tree.slot_values(node).to_vec();
    let mut changes = Vec::new();
    for (&field, value) in fields.iter().zip(values) {
        if value == 0 {
            continue;
        }
        let new = if value & LIST_BIT != 0 {
            visit_list(v, value, |v, n| v.visit(n))
        } else {
            match v.visit(value) {
                Visited::Removed => 0,
                Visited::One(new) => new,
                Visited::Many(new) => new.first().copied().unwrap_or(0),
            }
        };
        if new != value {
            changes.push((field, new));
        }
    }
    v.factory().update(node, &changes)
}

impl Factory {
    pub fn new(tree: Tree) -> Factory {
        let parsed = tree.nodes.len() as NodeId;
        Factory { tree, nodes: EmitNodes::default(), temporary_copies: HashMap::default(), static_this: HashMap::default(), parsed, helpers: Vec::new(), helper_references: Vec::new(), external_helpers: false, late_helpers: HashSet::default(), block_helpers: HashMap::default(), module_body: 0, plain_names: HashSet::default(), ordered_names: Vec::new(), ordered_of: HashMap::default(), chosen_names: HashMap::default(), file_names: HashSet::default(), accessor_storage: HashMap::default(), reference_locations: HashMap::default(), generated_imports: HashMap::default(), exported_locals: HashMap::default(), custom_prologue: HashSet::default(), reuse_temporaries: HashSet::default(), temporaries: HashSet::default(), loop_temporaries: HashSet::default(), temporary_names: HashSet::default(), unique_bases: HashMap::default(), private_variables: HashMap::default(), default_names: HashMap::default(), generated: HashSet::default(), reserved: HashSet::default(), reserved_names: Vec::new() }
    }

    pub fn helper(&mut self, priority: u8, text: &'static str) {
        if !self.helpers.iter().any(|h| h.2 == text) {
            self.helpers.push((priority, 0, text));
        }
    }

    /// A helper without a priority that a module transform asks for, after every other
    /// transform has had its say.
    pub fn late_helper(&mut self, text: &'static str) {
        if !self.helpers.iter().any(|h| h.2 == text) {
            self.helpers.push((u8::MAX, u32::MAX, text));
        }
    }

    /// A helper without a priority, asked for by what stands at `place` in the source.
    pub fn helper_at(&mut self, place: u32, text: &'static str) {
        match self.helpers.iter_mut().find(|h| h.2 == text) {
            Some(helper) => helper.1 = helper.1.min(place + 1),
            None => self.helpers.push((u8::MAX, place + 1, text)),
        }
    }

    /// An identifier that names a helper where it is called (`EmitFlags.HelperName`): with
    /// `importHelpers` it is reached through `tslib`.
    pub fn helper_name(&mut self, name: &str) -> NodeId {
        let name: Vec<u16> = name.encode_utf16().collect();
        let node = self.identifier(&name);
        self.helper_references.push(node);
        node
    }

    /// The names the helpers asked for so far are imported by.
    pub fn helper_import_names(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> =
            self.helpers.iter().filter(|h| !self.late_helpers.contains(h.2)).filter_map(|h| h.2.strip_prefix("var ")?.split_whitespace().next()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// A temporary whose name is given by [`Factory::name_temporaries`].
    pub fn temporary(&mut self) -> NodeId {
        let name = self.identifier(&[]);
        self.temporaries.insert(name);
        name
    }

    /// `createLoopVariable`
    pub fn loop_variable(&mut self) -> NodeId {
        let name = self.temporary();
        self.loop_temporaries.insert(name);
        name
    }

    /// Makes `node` one more identifier that writes an [`Factory::ordered_name`], in place.
    pub fn rename(&mut self, node: NodeId, name: usize) {
        let data = self.tree.node_mut(node);
        data.kind = k::IDENTIFIER;
        data.parent = 0;
        self.ordered_names[name].2.push(node);
        self.ordered_of.insert(node, name);
    }

    /// `var _a, _b;` after the directives of `statements`.
    pub fn declare_variables(&mut self, mut statements: Vec<NodeId>, names: Vec<NodeId>) -> Vec<NodeId> {
        let declarations = names
            .into_iter()
            .map(|name| {
                let declaration = self.make(k::VARIABLE_DECLARATION, &[(F::Name, name)]);
                self.add_emit_flags(declaration, crate::node::emit::NO_NESTED_SOURCE_MAPS);
                declaration
            })
            .collect();
        let declarations = self.list(declarations);
        let list = self.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        let statement = self.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
        self.custom_prologue.insert(statement);
        let prologue = statements
            .iter()
            .take_while(|&&s| self.tree.kind(s) == k::EXPRESSION_STATEMENT && self.tree.kind(self.tree.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        statements.insert(prologue, statement);
        statements
    }

    pub fn return_block(&mut self, expression: NodeId) -> NodeId {
        // The parentheses a concise body needed are not needed after `return`.
        let expression = if expression >= self.parsed && self.tree.kind(expression) == k::PARENTHESIZED_EXPRESSION {
            self.tree.child(expression, F::Expression)
        } else {
            expression
        };
        let statement = self.make(k::RETURN_STATEMENT, &[(F::Expression, expression)]);
        self.range_of(statement, expression);
        let statements = self.list(vec![statement]);
        let block = self.make(k::BLOCK, &[(F::Statements, statements)]);
        self.range_of(block, expression);
        block
    }

    /// An identifier named `base_1`, `base_2`, … when it is printed.
    pub fn unique_identifier(&mut self, base: &[u16]) -> NodeId {
        let name = self.identifier(&[]);
        self.unique_bases.insert(name, base.to_vec());
        name
    }

    /// The name a variable holding a private member gets: `_C_x`, or `_C_x_1` where taken.
    pub fn private_variable(&mut self, prefix: &str, base: &str, suffix: &str) -> NodeId {
        let name = self.identifier(&[]);
        self.private_variables.insert(name, (format!("{prefix}{base}"), suffix.to_string()));
        name
    }

    /// `default_1`, the name an anonymous class that is the default export is given.
    pub fn default_name(&mut self, class: NodeId) -> Vec<u16> {
        let key = self.original(class);
        if let Some(name) = self.default_names.get(&key) {
            return name.clone();
        }
        let name = self.unique_name("default");
        self.default_names.insert(key, name.clone());
        name
    }

    /// Gives a class that is the default export the name a transform already made for it.
    pub fn set_default_name(&mut self, class: NodeId, name: Vec<u16>) {
        let key = self.original(class);
        self.default_names.insert(key, name);
    }

    pub(crate) fn optimistic_name(&mut self, stem: &str, suffix: &str) -> Vec<u16> {
        let numbered = if stem.ends_with('_') { stem.to_string() } else { format!("{stem}_") };
        let mut i = 0;
        loop {
            let text = if i == 0 { format!("{stem}{suffix}") } else { format!("{numbered}{i}{suffix}") };
            let name: Vec<u16> = text.encode_utf16().collect();
            let taken = self.tree.atoms.find(&name).is_some() && !self.temporary_names.contains(&name);
            if !taken && !self.generated.contains(&name) && !self.reserved_names.contains(&name) {
                self.generated.insert(name.clone());
                return name;
            }
            i += 1;
        }
    }

    pub fn unique_name(&mut self, base: &str) -> Vec<u16> {
        for i in 1.. {
            let name: Vec<u16> = format!("{base}_{i}").encode_utf16().collect();
            if self.tree.atoms.find(&name).is_none() && self.generated.insert(name.clone()) {
                return name;
            }
        }
        unreachable!()
    }

    /// `base_1` as a name that only the functions inside this one must not reuse.
    fn scoped_name(&mut self, base: &str) -> Vec<u16> {
        for i in 1.. {
            let name: Vec<u16> = format!("{base}_{i}").encode_utf16().collect();
            // An atom made for a name given out here is not one the source holds.
            let taken = self.tree.atoms.find(&name).is_some() && !self.temporary_names.contains(&name);
            if !taken && !self.generated.contains(&name) && !self.reserved_names.contains(&name) {
                self.temporary_names.insert(name.clone());
                self.reserved_names.push(name.clone());
                return name;
            }
        }
        unreachable!()
    }

    /// A `base_1` name to be numbered when the file is whole.
    pub fn ordered_name(&mut self, base: &str) -> usize {
        self.named(base, NameKind::Numbered)
    }

    /// A name numbered when the file is whole, in the way `kind` says.
    pub fn named(&mut self, base: &str, kind: NameKind) -> usize {
        self.ordered_names.push((base.encode_utf16().collect(), kind, Vec::new()));
        self.ordered_names.len() - 1
    }

    /// An identifier that writes an [`Factory::ordered_name`].
    pub fn ordered_identifier(&mut self, name: usize) -> NodeId {
        let node = self.identifier(&[]);
        self.ordered_names[name].2.push(node);
        self.ordered_of.insert(node, name);
        node
    }

    /// The emitter numbers the names a function body declares when it gets to the body: after
    /// all of those of the scope that holds it (`generateNames`).
    fn name_in_order(&mut self, scope: NodeId) {
        let reserved = self.reserved_names.len();
        let mut functions = Vec::new();
        let mut stack = vec![scope];
        while let Some(node) = stack.pop() {
            // A class body declares its names when the emitter gets to it, as a function does.
            let kind = self.tree.kind(node);
            if node != scope && (ferroedit_ts_syntax::utilities::is_function_like_kind(kind) || kind == k::CLASS_STATIC_BLOCK_DECLARATION) {
                functions.push(node);
                continue;
            }
            if let Some(&name) = self.ordered_of.get(&node) {
                let nodes = std::mem::take(&mut self.ordered_names[name].2);
                if !nodes.is_empty() {
                    let atom = self.name_atom(name);
                    for node in nodes {
                        self.tree.node_mut(node).text = atom;
                    }
                }
            }
            let mut children = Vec::new();
            self.tree.for_each_child(node, &mut |child| {
                children.push(child);
                false
            });
            stack.extend(children.into_iter().rev());
        }
        for function in functions {
            self.name_in_order(function);
        }
        self.reserved_names.truncate(reserved);
    }

    /// The text of an ordered name, chosen the first time it is asked for.
    fn name_atom(&mut self, name: usize) -> u32 {
        if let Some(&atom) = self.chosen_names.get(&name) {
            return atom;
        }
        let (base, kind, _) = &self.ordered_names[name];
        let (base, kind) = (String::from_utf16_lossy(base), *kind);
        let text = match kind {
            NameKind::Numbered => self.unique_name(&base),
            NameKind::OfTheFile => self.file_name(&base),
            NameKind::OfTheScope => self.free_in_scope(&base),
            NameKind::Again(other) => {
                let other = self.name_atom(other);
                let base = String::from_utf16_lossy(self.tree.atoms.get(other));
                self.unique_name(&base)
            }
        };
        let atom = self.tree.atoms.intern(&text);
        self.chosen_names.insert(name, atom);
        atom
    }

    /// `name`, or `name_1`, where the source has neither (`isFileLevelUniqueName`).
    fn file_name(&mut self, base: &str) -> Vec<u16> {
        let mut name: Vec<u16> = base.encode_utf16().collect();
        let mut i = 0;
        while self.tree.atoms.find(&name).is_some() && !self.file_names.contains(&name) {
            i += 1;
            name = format!("{base}_{i}").encode_utf16().collect();
        }
        self.file_names.insert(name.clone());
        name
    }

    /// `name`, or `name_1`, that this scope and those around it do not hold.
    fn free_in_scope(&mut self, base: &str) -> Vec<u16> {
        let mut name: Vec<u16> = base.encode_utf16().collect();
        let mut i = 0;
        loop {
            let taken = self.tree.atoms.find(&name).is_some() && !self.temporary_names.contains(&name);
            if !taken && !self.generated.contains(&name) && !self.reserved_names.contains(&name) {
                self.temporary_names.insert(name.clone());
                self.reserved_names.push(name.clone());
                return name;
            }
            i += 1;
            name = format!("{base}_{i}").encode_utf16().collect();
        }
    }

    /// Whether the name is one that is made up once everything is transformed
    /// (`isGeneratedIdentifier`): it has no text yet, so it cannot be copied.
    /// Whether the name is one the transforms make up (`isGeneratedIdentifier`).
    pub fn is_generated(&self, n: NodeId) -> bool {
        self.is_temporary(n) || self.ordered_of.contains_key(&n) || n >= self.parsed && self.tree.kind(n) == k::IDENTIFIER && self.generated.contains(self.tree.text(n))
    }

    pub fn is_temporary(&self, n: NodeId) -> bool {
        self.temporaries.contains(&n) || self.temporary_copies.contains_key(&n) || self.unique_bases.contains_key(&n) || self.private_variables.contains_key(&n)
    }

    /// Names the temporaries `_a`, `_b`, … as they first appear in each function.
    pub fn name_temporaries(&mut self) {
        if !self.ordered_of.is_empty() {
            self.name_in_order(self.tree.root);
        }
        if !self.temporaries.is_empty() || !self.unique_bases.is_empty() || !self.private_variables.is_empty() {
            let count = &mut (0, false);
            self.name_declared(self.tree.root, count);
            self.name_in_scope(self.tree.root, count);
        }
    }

    fn name(&mut self, temporary: NodeId, count: &mut (u32, bool)) {
        // `_i`, once in each function, for a variable that counts a loop.
        if self.loop_temporaries.contains(&temporary) && !count.1 {
            let name: Vec<u16> = "_i".encode_utf16().collect();
            if !self.reserved_names.contains(&name) && (self.tree.atoms.find(&name).is_none() || self.temporary_names.contains(&name)) {
                count.1 = true;
                self.temporary_names.insert(name.clone());
                let atom = self.tree.atoms.intern(&name);
                self.tree.node_mut(temporary).text = atom;
                return;
            }
        }
        loop {
            let i = count.0;
            count.0 += 1;
            // `_i` and `_n` are kept for loops.
            if i == 8 || i == 13 {
                continue;
            }
            let name = if i < 26 { format!("_{}", char::from(b'a' + i as u8)) } else { format!("_{}", i - 26) };
            let name: Vec<u16> = name.encode_utf16().collect();
            if self.reserved_names.contains(&name) {
                continue;
            }
            if self.tree.atoms.find(&name).is_some() {
                // Taken in the source; names of temporaries are not interned there.
                if !self.temporary_names.contains(&name) {
                    continue;
                }
            }
            self.temporary_names.insert(name.clone());
            let atom = self.tree.atoms.intern(&name);
            self.tree.node_mut(temporary).text = atom;
            return;
        }
    }

    /// Gives `node` the name it is waiting for, if it is waiting for one.
    fn name_now(&mut self, node: NodeId, count: &mut (u32, bool)) {
        if self.temporaries.remove(&node) {
            self.name(node, count);
            if self.reserved.contains(&node) {
                let name = self.tree.text(node).to_vec();
                self.reserved_names.push(name);
            }
        }
        if let Some((stem, suffix)) = self.private_variables.remove(&node) {
            let name = self.optimistic_name(&stem, &suffix);
            let atom = self.tree.atoms.intern(&name);
            self.tree.node_mut(node).text = atom;
        }
        if let Some(base) = self.unique_bases.remove(&node) {
            let name = self.scoped_name(&String::from_utf16_lossy(&base));
            let atom = self.tree.atoms.intern(&name);
            self.tree.node_mut(node).text = atom;
        }
    }

    /// The names a scope declares are picked, in the order it declares them, as soon as it is
    /// entered: the emitter does that before it writes anything (`generateNames`).
    fn name_declared(&mut self, scope: NodeId, count: &mut (u32, bool)) {
        let mut stack = vec![scope];
        let mut declared = Vec::new();
        while let Some(node) = stack.pop() {
            if matches!(self.tree.kind(node), k::VARIABLE_DECLARATION | k::PARAMETER | k::BINDING_ELEMENT) {
                declared.push(self.tree.child(node, F::Name));
            }
            let mut children = Vec::new();
            self.tree.for_each_child(node, &mut |child| {
                children.push(child);
                false
            });
            stack.extend(children.into_iter().rev().filter(|&c| !ferroedit_ts_syntax::utilities::is_function_like_kind(self.tree.kind(c))));
        }
        for name in declared {
            let source = self.temporary_copies.get(&name).copied().unwrap_or(name);
            self.name_now(source, count);
        }
    }

    fn name_in_scope(&mut self, node: NodeId, count: &mut (u32, bool)) {
        self.name_now(node, count);
        if let Some(&source) = self.temporary_copies.get(&node) {
            self.name_now(source, count);
            let atom = self.tree.node(source).text;
            self.tree.node_mut(node).text = atom;
        }
        let mut children = Vec::new();
        self.tree.for_each_child(node, &mut |child| {
            children.push(child);
            false
        });
        for child in children {
            // (A function that a later transform rewrote is known by the one it was made from.)
            let reuses = self.reuse_temporaries.contains(&child) || self.reuse_temporaries.contains(&self.original(child));
            if ferroedit_ts_syntax::utilities::is_function_like_kind(self.tree.kind(child)) && !reuses {
                let reserved = self.reserved_names.len();
                let count = &mut (0, false);
                self.name_declared(child, count);
                self.name_in_scope(child, count);
                self.reserved_names.truncate(reserved);
            } else {
                if reuses {
                    self.name_declared(child, count);
                }
                self.name_in_scope(child, count);
            }
        }
    }

    pub fn info(&mut self, n: NodeId) -> &mut EmitNode {
        self.nodes.entry(n).or_default()
    }

    pub fn add_emit_flags(&mut self, n: NodeId, flags: u32) {
        self.info(n).flags |= flags;
    }

    pub fn is_class_wrapper(&self, n: NodeId) -> bool {
        self.nodes.get(&n).is_some_and(|e| e.class_wrapper)
    }

    pub fn emit_flags(&self, n: NodeId) -> u32 {
        self.nodes.get(&n).map_or(0, |e| e.flags)
    }

    /// The parsed node that `n` is or was made from.
    pub fn original(&self, mut n: NodeId) -> NodeId {
        while let Some(o) = self.nodes.get(&n).map(|e| e.original).filter(|&o| o != 0) {
            n = o;
        }
        n
    }

    fn alloc(&mut self, kind: u16) -> NodeId {
        let id = self.tree.alloc(kind);
        let node = self.tree.node_mut(id);
        node.pos = SYNTHESIZED;
        node.end = SYNTHESIZED;
        id
    }

    pub fn make(&mut self, kind: u16, children: &[(F, u32)]) -> NodeId {
        let id = self.alloc(kind);
        for &(field, value) in children {
            let value = self.placed(kind, id, field, value, children);
            self.tree.set(id, field, value);
        }
        id
    }

    pub fn list(&mut self, nodes: Vec<NodeId>) -> u32 {
        self.tree.add_list(NodeList { pos: -1, end: -1, has_trailing_comma: false, is_missing: false, nodes })
    }

    /// A list with the range of another, or of a node.
    pub fn list_at(&mut self, nodes: Vec<NodeId>, pos: i32, end: i32) -> u32 {
        self.tree.add_list(NodeList { pos, end, has_trailing_comma: false, is_missing: false, nodes })
    }

    /// `idText` of a name, or the text of a literal: an escaped name that begins with three
    /// underscores has one too many.
    pub fn id_text(&self, n: NodeId) -> Vec<u16> {
        let text = self.tree.text(n);
        let named = matches!(self.tree.kind(n), k::IDENTIFIER | k::PRIVATE_IDENTIFIER);
        if named && text.starts_with(&[95, 95, 95]) {
            text[1..].to_vec()
        } else {
            text.to_vec()
        }
    }

    pub fn identifier(&mut self, text: &[u16]) -> NodeId {
        let atom = self.tree.atoms.intern(text);
        let id = self.alloc(k::IDENTIFIER);
        self.tree.node_mut(id).text = atom;
        id
    }

    pub fn string(&mut self, text: &[u16]) -> NodeId {
        let atom = self.tree.atoms.intern(text);
        let id = self.alloc(k::STRING_LITERAL);
        self.tree.node_mut(id).text = atom;
        id
    }

    pub fn number(&mut self, text: &str) -> NodeId {
        let atom = self.tree.atoms.intern(&text.encode_utf16().collect::<Vec<_>>());
        let id = self.alloc(k::NUMERIC_LITERAL);
        self.tree.node_mut(id).text = atom;
        id
    }

    pub fn token(&mut self, kind: u16) -> NodeId {
        self.alloc(kind)
    }

    /// A made node with the kind, text and children of another.
    pub fn clone_node(&mut self, n: NodeId) -> NodeId {
        let source = self.tree.node(n).clone();
        let values = self.tree.slot_values(n).to_vec();
        let id = self.alloc(source.kind);
        let slots_at = self.tree.node(id).slots as usize;
        self.tree.slots[slots_at..slots_at + values.len()].copy_from_slice(&values);
        let node = self.tree.node_mut(id);
        node.text = source.text;
        node.raw = source.raw;
        node.bits = source.bits;
        node.aux = source.aux;
        node.flags = source.flags;
        self.set_original(id, n);
        // A copy of a name that is yet to be numbered is numbered with it.
        if let Some(&name) = self.ordered_of.get(&n) {
            self.ordered_names[name].2.push(id);
            self.ordered_of.insert(id, name);
        }
        let source = self.temporary_copies.get(&n).copied().unwrap_or(n);
        if self.temporaries.contains(&source) || self.unique_bases.contains_key(&source) {
            self.temporary_copies.insert(id, source);
        }
        id
    }

    pub fn set_range(&mut self, n: NodeId, pos: u32, end: u32) {
        let node = self.tree.node_mut(n);
        node.pos = pos;
        node.end = end;
    }

    pub fn range_of(&mut self, n: NodeId, from: NodeId) {
        let (pos, end) = (self.tree.node(from).pos, self.tree.node(from).end);
        self.set_range(n, pos, end);
    }

    /// `setOriginalNode`, which also takes over what the emitter kept for the original.
    pub fn set_original(&mut self, n: NodeId, original: NodeId) {
        let inherited = self.nodes.get(&original).cloned();
        let info = self.info(n);
        info.original = original;
        if let Some(from) = inherited {
            info.flags |= from.flags;
            info.comment_range = info.comment_range.or(from.comment_range);
            info.source_map_range = info.source_map_range.or(from.source_map_range);
            info.starts_on_new_line = info.starts_on_new_line.or(from.starts_on_new_line);
            if info.assigned_name == 0 {
                info.assigned_name = from.assigned_name;
            }
            info.private_statics |= from.private_statics;
            info.class_wrapper |= from.class_wrapper;
            if info.leading_comments.is_empty() {
                info.leading_comments = from.leading_comments;
            }
            info.close_brace_range = info.close_brace_range.or(from.close_brace_range);
            if info.class_this == 0 {
                info.class_this = from.class_this;
            }
        }
    }

    /// The node with some properties changed: the same node where none is.
    pub fn update(&mut self, n: NodeId, changes: &[(F, u32)]) -> NodeId {
        if changes.iter().all(|&(field, value)| self.tree.slot(n, field) == value) {
            return n;
        }
        let source = self.tree.node(n).clone();
        let fields = slots(source.kind);
        let values = self.tree.slot_values(n).to_vec();
        let id = self.tree.alloc(source.kind);
        {
            let node = self.tree.node_mut(id);
            node.pos = source.pos;
            node.end = source.end;
            node.text = source.text;
            node.raw = source.raw;
            node.bits = source.bits;
            node.aux = source.aux;
            node.flags = source.flags;
        }
        for (&field, value) in fields.iter().zip(values) {
            self.tree.set(id, field, value);
        }
        for &(field, value) in changes {
            self.tree.set(id, field, value);
        }
        // The rules run on the properties that changed, with the others in place.
        let all: Vec<(F, u32)> = fields.iter().map(|&f| (f, self.tree.slot(id, f))).collect();
        for &(field, value) in changes {
            let placed = self.placed(source.kind, id, field, value, &all);
            self.tree.set(id, field, placed);
        }
        self.set_original(id, n);
        id
    }

    /// The operand of a made prefix operator, in parentheses where it needs them.
    pub fn parenthesize_operand(&mut self, n: NodeId) -> NodeId {
        let operand = self.tree.child(n, F::Operand);
        let wrapped = self.parenthesize(operand, Paren::PrefixOperand);
        self.tree.set(n, F::Operand, wrapped);
        n
    }

    /// `n` as written in `place`: in parentheses where the rules ask for them.
    pub fn parenthesize(&mut self, n: NodeId, place: Paren) -> NodeId {
        if n == 0 || !needs_parentheses(&self.tree, n, place) {
            return n;
        }
        let wrapped = self.alloc(k::PARENTHESIZED_EXPRESSION);
        self.tree.set(wrapped, F::Expression, n);
        if takes_range(place) {
            self.range_of(wrapped, n);
        }
        wrapped
    }

    /// The value of a property as the factory stores it.
    fn placed(&mut self, kind: u16, node: NodeId, field: F, value: u32, all: &[(F, u32)]) -> u32 {
        if value == 0 {
            return 0;
        }
        // A link of an optional chain may follow another without parentheses.
        if field == F::Expression
            && matches!(kind, k::CALL_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
            && self.tree.flags(node) & flags::OPTIONAL_CHAIN != 0
            && value & LIST_BIT == 0
        {
            let mut inner = value;
            while self.tree.kind(inner) == k::PARTIALLY_EMITTED_EXPRESSION {
                inner = self.tree.child(inner, F::Expression);
            }
            if self.tree.flags(inner) & flags::OPTIONAL_CHAIN != 0 {
                return value;
            }
        }
        let other = |wanted: F| all.iter().find(|(f, _)| *f == wanted).map_or(0, |&(_, v)| v);
        let place = match (kind, field) {
            (k::CALL_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION, F::Expression) => Paren::LeftSideOfAccess,
            (k::EXPRESSION_WITH_TYPE_ARGUMENTS | k::NON_NULL_EXPRESSION, F::Expression) => Paren::LeftSideOfAccess,
            (k::TAGGED_TEMPLATE_EXPRESSION, F::Tag) | (k::DECORATOR, F::Expression) => Paren::LeftSideOfAccess,
            (k::NEW_EXPRESSION, F::Expression) => Paren::ExpressionOfNew,
            (k::DELETE_EXPRESSION | k::TYPE_OF_EXPRESSION | k::VOID_EXPRESSION | k::AWAIT_EXPRESSION, F::Expression) => Paren::PrefixOperand,
            (k::TYPE_ASSERTION_EXPRESSION, F::Expression) => Paren::PrefixOperand,
            (k::PREFIX_UNARY_EXPRESSION, F::Operand) => Paren::PrefixOperand,
            (k::POSTFIX_UNARY_EXPRESSION, F::Operand) => Paren::PostfixOperand,
            (k::BINARY_EXPRESSION, F::Left | F::Right) => {
                let operator = other(F::OperatorToken);
                if operator == 0 {
                    Paren::None
                } else if field == F::Left {
                    Paren::LeftOfBinary(self.tree.kind(operator))
                } else {
                    Paren::RightOfBinary(self.tree.kind(operator), other(F::Left))
                }
            }
            (k::CONDITIONAL_EXPRESSION, F::Condition) => Paren::ConditionOfConditional,
            (k::CONDITIONAL_EXPRESSION, F::WhenTrue | F::WhenFalse) => Paren::BranchOfConditional,
            (k::YIELD_EXPRESSION | k::SPREAD_ELEMENT | k::SPREAD_ASSIGNMENT | k::CASE_CLAUSE, F::Expression) => Paren::DisallowedComma,
            (k::ARROW_FUNCTION, F::Body) => Paren::ConciseBody,
            (k::PROPERTY_ASSIGNMENT | k::VARIABLE_DECLARATION | k::PARAMETER | k::BINDING_ELEMENT | k::PROPERTY_DECLARATION | k::ENUM_MEMBER, F::Initializer) => {
                Paren::DisallowedComma
            }
            (k::SHORTHAND_PROPERTY_ASSIGNMENT, F::ObjectAssignmentInitializer) => Paren::DisallowedComma,
            (k::COMPUTED_PROPERTY_NAME, F::Expression) => Paren::ComputedPropertyName,
            (k::EXPORT_ASSIGNMENT, F::Expression) => {
                if self.tree.node(node).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0 {
                    Paren::RightOfBinary(k::EQUALS_TOKEN, 0)
                } else {
                    Paren::ExportDefault
                }
            }
            (k::EXPRESSION_STATEMENT, F::Expression) => return self.statement_expression(value),
            (k::CALL_EXPRESSION | k::NEW_EXPRESSION, F::Arguments) | (k::ARRAY_LITERAL_EXPRESSION, F::Elements) => {
                return self.parenthesize_list(value, Paren::DisallowedComma);
            }
            _ => Paren::None,
        };
        if value & LIST_BIT != 0 {
            value
        } else {
            self.parenthesize(value, place)
        }
    }

    fn parenthesize_list(&mut self, slot: u32, place: Paren) -> u32 {
        if slot & LIST_BIT == 0 {
            return slot;
        }
        let list = self.tree.list_of(slot).clone();
        let nodes: Vec<NodeId> = list.nodes.iter().map(|&n| self.parenthesize(n, place)).collect();
        if nodes == list.nodes {
            slot
        } else {
            self.tree.add_list(NodeList { nodes, ..list })
        }
    }

    /// `parenthesizeExpressionOfExpressionStatement`: a function called where it is written is
    /// what goes in parentheses, not the call.
    fn statement_expression(&mut self, n: NodeId) -> NodeId {
        let mut call = n;
        while self.tree.kind(call) == k::PARTIALLY_EMITTED_EXPRESSION {
            call = self.tree.child(call, F::Expression);
        }
        if self.tree.kind(call) == k::CALL_EXPRESSION {
            let callee = self.tree.child(call, F::Expression);
            let mut inner = callee;
            while self.tree.kind(inner) == k::PARTIALLY_EMITTED_EXPRESSION {
                inner = self.tree.child(inner, F::Expression);
            }
            if matches!(self.tree.kind(inner), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                let wrapped = self.alloc(k::PARENTHESIZED_EXPRESSION);
                self.tree.set(wrapped, F::Expression, callee);
                self.range_of(wrapped, callee);
                // The callee is set directly: the rule for a left side would leave it bare.
                let updated = self.copy_with(call, F::Expression, wrapped);
                return if call == n { updated } else { self.restore_partial(n, updated) };
            }
        }
        self.parenthesize(n, Paren::ExpressionStatement)
    }

    fn copy_with(&mut self, n: NodeId, field: F, value: u32) -> NodeId {
        let source = self.tree.node(n).clone();
        let values = self.tree.slot_values(n).to_vec();
        let id = self.tree.alloc(source.kind);
        let start = self.tree.node(id).slots as usize;
        self.tree.slots[start..start + values.len()].copy_from_slice(&values);
        let node = self.tree.node_mut(id);
        node.pos = source.pos;
        node.end = source.end;
        node.bits = source.bits;
        node.flags = source.flags;
        self.tree.set(id, field, value);
        self.set_original(id, n);
        id
    }

    fn restore_partial(&mut self, outer: NodeId, inner: NodeId) -> NodeId {
        if self.tree.kind(outer) != k::PARTIALLY_EMITTED_EXPRESSION {
            return inner;
        }
        let child = self.tree.child(outer, F::Expression);
        let restored = self.restore_partial(child, inner);
        self.copy_with(outer, F::Expression, restored)
    }
}
