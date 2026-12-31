//! What `transformES2015` writes as other names once every transform has run: `this` where a
//! function captured it, and block-scoped names that would collide as `var`s
//! (`onSubstituteNode`).

use ferroedit_ts_syntax::ast::{NodeId, LIST_BIT};
use ferroedit_ts_syntax::hash::HashMap;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::{slots, F};
use ferroedit_ts_syntax::utilities as u;

use super::super::generators::Catches;
use super::super::Resolver;
use super::Substitute;
use crate::factory::{Factory, NameKind};
use crate::node::emit as ef;

struct Walk<'a> {
    f: &'a mut Factory,
    resolver: &'a mut dyn Resolver,
    this_name: Option<usize>,
    renames: bool,
    /// The name given to each renamed declaration.
    names: HashMap<NodeId, usize>,
    catches: Catches,
}

pub fn substitute(f: &mut Factory, resolver: &mut dyn Resolver, what: Substitute, catches: Catches) {
    if !what.captures_this && !what.renames && catches.renamed.is_empty() {
        return;
    }
    let root = f.tree.root;
    let mut walk = Walk { f, resolver, this_name: what.this_name.filter(|_| what.captures_this), renames: what.renames, names: HashMap::default(), catches };
    walk.node(root, false, false);
}

impl Walk<'_> {
    fn name_for(&mut self, declaration: NodeId) -> Option<usize> {
        let tree = &self.f.tree;
        let name = tree.child(declaration, F::Name);
        if name == 0 || tree.kind(name) != k::IDENTIFIER {
            return None;
        }
        if let Some(&id) = self.names.get(&name) {
            return Some(id);
        }
        let base = String::from_utf16_lossy(&self.f.id_text(name));
        let id = self.f.named(&base, NameKind::Numbered);
        self.names.insert(name, id);
        Some(id)
    }

    fn is_internal(&self, n: NodeId) -> bool {
        self.f.emit_flags(n) & ef::INTERNAL_NAME != 0
    }

    /// An identifier, in a place where it is read or written as an expression or not.
    fn identifier(&mut self, n: NodeId, expression: bool) {
        if !self.renames && self.catches.renamed.is_empty() || self.f.is_generated(n) || self.is_internal(n) || self.f.emit_flags(n) & ef::HELPER_NAME != 0 {
            return;
        }
        let original = self.f.original(n);
        if original >= self.f.parsed || self.f.tree.kind(original) != k::IDENTIFIER {
            return;
        }
        if expression {
            if self.renames {
                self.colliding(n, original);
            }
            if !self.f.is_generated(n) && self.catches.renamed.contains(&self.f.id_text(n)) {
                let declaration = self.resolver.referenced_value_declaration(original);
                if let Some(&id) = self.catches.names.get(&declaration) {
                    self.f.rename(n, id);
                }
            }
        } else if self.renames {
            self.colliding_declaration(n, original);
        }
    }

    fn colliding(&mut self, n: NodeId, original: NodeId) {
        let declaration = self.resolver.declaration_with_colliding_name(original);
        if declaration == 0 {
            return;
        }
        if matches!(self.f.tree.kind(declaration), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) && self.part_of_class_body(declaration, original) {
            return;
        }
        if let Some(id) = self.name_for(declaration) {
            self.f.rename(n, id);
        }
    }

    fn colliding_declaration(&mut self, n: NodeId, original: NodeId) {
        let parent = self.f.tree.node(original).parent;
        if parent != 0
            && matches!(self.f.tree.kind(parent), k::BINDING_ELEMENT | k::CLASS_DECLARATION | k::ENUM_DECLARATION | k::VARIABLE_DECLARATION)
            && self.f.tree.child(parent, F::Name) == original
            && self.resolver.is_declaration_with_colliding_name(parent)
        {
            if let Some(id) = self.name_for(parent) {
                self.f.rename(n, id);
            }
        }
    }

    /// Whether the name stands in a member of the class it names.
    fn part_of_class_body(&self, declaration: NodeId, node: NodeId) -> bool {
        let tree = &self.f.tree;
        let (class, name) = (tree.node(declaration), tree.node(node));
        if node == declaration || name.end <= class.pos || name.pos >= class.end {
            return false;
        }
        let mut current = node;
        while current != 0 && current != declaration {
            let parent = tree.node(current).parent;
            if parent == declaration
                && matches!(
                    tree.kind(current),
                    k::CONSTRUCTOR
                        | k::PROPERTY_DECLARATION
                        | k::METHOD_DECLARATION
                        | k::GET_ACCESSOR
                        | k::SET_ACCESSOR
                        | k::SEMICOLON_CLASS_ELEMENT
                        | k::CLASS_STATIC_BLOCK_DECLARATION
                )
            {
                return true;
            }
            current = parent;
        }
        false
    }

    fn node(&mut self, n: NodeId, captures: bool, name_position: bool) {
        let kind = self.f.tree.kind(n);
        match kind {
            k::IDENTIFIER => {
                if self.f.helper_references.contains(&n) || self.f.is_temporary(n) {
                    return;
                }
                return self.identifier(n, !name_position);
            }
            k::THIS_KEYWORD => {
                if captures && self.f.emit_flags(n) & ef::NO_SUBSTITUTION == 0 {
                    if let Some(id) = self.this_name {
                        self.f.rename(n, id);
                    }
                }
                return;
            }
            _ => {}
        }
        let captures = if u::is_function_like_kind(kind) { self.f.emit_flags(n) & ef::CAPTURES_THIS != 0 } else { captures };
        let fields = slots(kind);
        let values = self.f.tree.slot_values(n).to_vec();
        for (&field, value) in fields.iter().zip(values) {
            if value == 0 {
                continue;
            }
            // A shorthand property that is still one reads the name it writes.
            let is_name = matches!(field, F::Name | F::PropertyName | F::Label) && kind != k::SHORTHAND_PROPERTY_ASSIGNMENT;
            if value & LIST_BIT != 0 {
                for child in self.f.tree.list_of(value).nodes.clone() {
                    self.node(child, captures, false);
                }
            } else {
                self.node(value, captures, is_name);
            }
        }
    }
}
