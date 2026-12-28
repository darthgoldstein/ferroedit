//! `getReferencesAtPosition`, `findRenameLocations`, `getRenameInfo` and the semantic half of
//! `getDocumentHighlights`: `findAllReferences.ts`, `importTracker.ts` and `rename.ts`.

use ferroedit_ts_syntax::hash::{HashMap, HashSet};

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_syntax::chars;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::quick_info::{meaning, Touched};
use super::signature_help::is_type_node_kind;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf, type_flags as tf};

/// A place in a file of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceSpan {
    pub file_name: String,
    pub start: u32,
    pub length: u32,
    /// Whether the reference writes to what it names.
    pub write: bool,
}

/// What `getRenameInfo` answers.
#[derive(Debug, Clone, Default)]
pub struct RenameInfo {
    pub can_rename: bool,
    /// Why it can't be renamed.
    pub error: &'static str,
    pub kind: &'static str,
    pub display_name: Vec<u16>,
    pub full_display_name: Vec<u16>,
    pub kind_modifiers: String,
    pub trigger_start: u32,
    pub trigger_length: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    Highlights,
    References,
    Rename,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImportExport {
    Import,
    Export,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    Named,
    Default,
    ExportEquals,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Special {
    None,
    Constructor,
    Class,
}

/// A name, keyword or literal the search is at: a node, or a token under one.
#[derive(Clone, Copy)]
pub(crate) struct Loc {
    pub node: Node,
    pub keyword: Option<u16>,
    pub start: u32,
    pub end: u32,
}

impl From<Touched> for Loc {
    fn from(t: Touched) -> Loc {
        Loc { node: t.node, keyword: t.keyword, start: t.start, end: t.end }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    file: u32,
    start: u32,
    end: u32,
    write: bool,
}

struct Group {
    symbol: SymbolId,
    entries: Vec<Entry>,
}

#[derive(Clone)]
struct Search {
    symbol: SymbolId,
    coming_from: Option<ImportExport>,
    text: Vec<u16>,
    all: Vec<SymbolId>,
}

struct State {
    files: Vec<usize>,
    use_: Use,
    meaning: u32,
    special: Special,
    groups: Vec<Group>,
    by_symbol: HashMap<SymbolId, usize>,
    searched: HashSet<(u32, SymbolId)>,
    seen_re_export: HashSet<Node>,
    direct_imports: Option<HashMap<SymbolId, Vec<Node>>>,
}

#[derive(Clone, Copy)]
struct ExportInfo {
    module: SymbolId,
    kind: ExportKind,
}

impl<'p> Checker<'p> {
    pub fn references_at(&mut self, file: usize, position: usize) -> Option<Vec<ReferenceSpan>> {
        self.semantic_diagnostics(file);
        let location = self.location_at(file, position)?;
        let files: Vec<usize> = (0..self.program.files.len()).collect();
        let entries = self.referenced_entries(location, &files, Use::References)?;
        Some(entries.into_iter().map(|e| self.span_of_entry(e)).collect())
    }

    /// The identifiers that refer to what `name` names, its declarations included.
    pub(crate) fn referencing_identifiers(&mut self, name: Node) -> Vec<Node> {
        self.referencing_identifiers_at(name.file as usize, self.fix_start(name) as usize)
    }

    /// The identifiers that refer to what is written at `position`.
    pub(crate) fn referencing_identifiers_at(&mut self, file: usize, position: usize) -> Vec<Node> {
        let Some(location) = self.location_at(file, position) else { return Vec::new() };
        let files: Vec<usize> = (0..self.program.files.len()).collect();
        let entries = self.referenced_entries(location, &files, Use::References).unwrap_or_default();
        let mut out = Vec::new();
        let mut by_file: Option<(u32, ferroedit_ts_syntax::hash::HashMap<(u32, u32), Node>)> = None;
        for entry in entries {
            if by_file.as_ref().is_none_or(|f| f.0 != entry.file) {
                let count = self.program.files[entry.file as usize].tree.nodes.len() as u32;
                let identifiers = (1..count)
                    .map(|id| Node { file: entry.file, id })
                    .filter(|&n| self.kind(n) == k::IDENTIFIER && self.end(n) > self.fix_start(n))
                    .map(|n| ((self.fix_start(n), self.end(n)), n))
                    .collect();
                by_file = Some((entry.file, identifiers));
            }
            if let Some(&node) = by_file.as_ref().and_then(|f| f.1.get(&(entry.start, entry.end))) {
                out.push(node);
            }
        }
        out
    }

    pub fn rename_locations(&mut self, file: usize, position: usize) -> Option<Vec<ReferenceSpan>> {
        self.semantic_diagnostics(file);
        let location = self.location_at(file, position)?;
        let location = self.adjusted_location(location, true);
        if !self.is_eligible_for_rename(location) {
            return None;
        }
        // The two tags of an element named for the host are renamed together.
        let parent = self.parent_of_loc(location);
        if self.kind_of_loc(location) == k::IDENTIFIER
            && matches!(self.kind(parent), k::JSX_OPENING_ELEMENT | k::JSX_CLOSING_ELEMENT)
            && self.is_jsx_intrinsic_tag(location.node)
        {
            let element = self.parent(parent);
            let opening = self.child(element, F::OpeningElement);
            let closing = self.child(element, F::ClosingElement);
            return Some(
                [opening, closing]
                    .into_iter()
                    .map(|tag| {
                        let name = self.child(tag, F::TagName);
                        let entry = self.entry_at_node(name);
                        self.span_of_entry(entry)
                    })
                    .collect(),
            );
        }
        let files: Vec<usize> = (0..self.program.files.len()).filter(|&f| !self.program.files[f].is_default_lib).collect();
        let entries = self.referenced_entries(location, &files, Use::Rename)?;
        Some(entries.into_iter().map(|e| self.span_of_entry(e)).collect())
    }

    /// The references in one file, for highlighting.
    pub(crate) fn highlighted_references(&mut self, location: Loc, file: usize) -> Option<Vec<ReferenceSpan>> {
        let entries = self.referenced_entries(location, &[file], Use::Highlights)?;
        Some(entries.into_iter().map(|e| self.span_of_entry(e)).collect())
    }

    fn span_of_entry(&self, entry: Entry) -> ReferenceSpan {
        let file_name = self.program.files[entry.file as usize].file_name.clone();
        ReferenceSpan { file_name, start: entry.start, length: entry.end.saturating_sub(entry.start), write: entry.write }
    }

    /// `getTouchingPropertyName`, or none where it answers the source file.
    pub(crate) fn location_at(&mut self, file: usize, position: usize) -> Option<Loc> {
        self.touched_name(file, position).map(Loc::from)
    }

    /// The locations at several positions of one file.
    fn locations_at(&mut self, file: usize, positions: &[usize]) -> Vec<Option<Loc>> {
        let source = &self.program.files[file];
        let mut tree = (*source.tree).clone();
        let written = source.tree.nodes.len();
        let mut cst = Cst::new(&mut tree, &source.text);
        positions
            .iter()
            .map(|&position| {
                let mut id = cst.touching_property_name(position);
                if id == cst.root() {
                    return None;
                }
                let (start, end) = (cst.start(id) as u32, cst.end(id) as u32);
                let mut keyword = None;
                if id as usize >= written {
                    keyword = Some(cst.kind(id));
                    while id as usize >= written {
                        id = cst.parent(id);
                    }
                }
                Some(Loc { node: Node { file: file as u32, id }, keyword, start, end })
            })
            .collect()
    }

    fn loc_of_node(&self, node: Node) -> Loc {
        let start = u::token_pos_of_node(self.tree(node), self.source(node), node.id) as u32;
        Loc { node, keyword: None, start, end: self.end(node) }
    }

    /// A keyword or punctuation written in `parent` at or after `from`.
    fn loc_of_token(&self, parent: Node, kind: u16, from: u32) -> Loc {
        let start = chars::skip_trivia(self.source(parent), from as usize) as u32;
        let length = ferroedit_ts_syntax::scanner::token_to_string(kind).len() as u32;
        Loc { node: parent, keyword: Some(kind), start, end: start + length }
    }

    fn kind_of_loc(&self, l: Loc) -> u16 {
        l.keyword.unwrap_or_else(|| self.kind(l.node))
    }

    pub(crate) fn parent_of_loc(&self, l: Loc) -> Node {
        if l.keyword.is_some() {
            l.node
        } else {
            self.parent(l.node)
        }
    }

    fn entry_at_node(&mut self, node: Node) -> Entry {
        let location = self.loc_of_node(node);
        self.entry_of(location)
    }

    /// `entryToDocumentSpan` with `isWriteAccessForReference`.
    fn entry_of(&mut self, l: Loc) -> Entry {
        if l.keyword.is_some() {
            return Entry { file: l.node.file, start: l.start, end: l.end, write: l.keyword == Some(k::DEFAULT_KEYWORD) };
        }
        let node = l.node;
        let (mut start, mut end) = (l.start, l.end);
        if matches!(self.kind(node), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) && end - start > 2 {
            start += 1;
            end -= 1;
        }
        let write = self.is_write_reference(node);
        Entry { file: node.file, start, end, write }
    }

    /// `nodeEntry`: a declaration stands for its name.
    fn node_entry(&mut self, node: Node) -> Entry {
        let name = self.name(node);
        self.entry_at_node(if name.is_some() { name } else { node })
    }

    fn is_write_reference(&mut self, node: Node) -> bool {
        let declaration = self.declaration_from_name(node);
        declaration.is_some() && self.is_declaration_write_access(declaration)
            || self.kind(node) == k::DEFAULT_KEYWORD
            || self.access_kind(node) != 0
    }

    fn declaration_from_name(&mut self, name: Node) -> Node {
        let parent = self.parent(name);
        if parent.is_none() {
            return Node::NONE;
        }
        let declaration = |c: &Self| u::is_declaration(c.tree(parent), parent.id);
        match self.kind(name) {
            k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL | k::IDENTIFIER => {
                if self.kind(name) != k::IDENTIFIER && self.kind(parent) == k::COMPUTED_PROPERTY_NAME {
                    return self.parent(parent);
                }
                if declaration(self) {
                    if self.name(parent) == name { parent } else { Node::NONE }
                } else if self.kind(parent) == k::QUALIFIED_NAME {
                    let tag = self.parent(parent);
                    if self.kind(tag) == k::JS_DOC_PARAMETER_TAG && self.name(tag) == parent { tag } else { Node::NONE }
                } else {
                    let binary = self.parent(parent);
                    if binary.is_some()
                        && self.kind(binary) == k::BINARY_EXPRESSION
                        && (self.node_symbol(binary) != 0 || self.node_symbol(self.child(binary, F::Left)) != 0)
                        && u::assignment_declaration_kind(self.tree(binary), binary.id) != 0
                        && self.name_of_declaration(binary) == name
                    {
                        binary
                    } else {
                        Node::NONE
                    }
                }
            }
            k::PRIVATE_IDENTIFIER => {
                if declaration(self) && self.name(parent) == name { parent } else { Node::NONE }
            }
            _ => Node::NONE,
        }
    }

    fn is_declaration_write_access(&mut self, node: Node) -> bool {
        if self.node_flags(node) & ferroedit_ts_syntax::ast::flags::AMBIENT != 0 {
            return true;
        }
        match self.kind(node) {
            k::BINARY_EXPRESSION
            | k::BINDING_ELEMENT
            | k::CLASS_DECLARATION
            | k::CLASS_EXPRESSION
            | k::DEFAULT_KEYWORD
            | k::ENUM_DECLARATION
            | k::ENUM_MEMBER
            | k::EXPORT_SPECIFIER
            | k::IMPORT_CLAUSE
            | k::IMPORT_EQUALS_DECLARATION
            | k::IMPORT_SPECIFIER
            | k::INTERFACE_DECLARATION
            | k::JS_DOC_CALLBACK_TAG
            | k::JS_DOC_TYPEDEF_TAG
            | k::JSX_ATTRIBUTE
            | k::MODULE_DECLARATION
            | k::NAMESPACE_EXPORT_DECLARATION
            | k::NAMESPACE_IMPORT
            | k::NAMESPACE_EXPORT
            | k::PARAMETER
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::TYPE_ALIAS_DECLARATION
            | k::TYPE_PARAMETER => true,
            k::PROPERTY_ASSIGNMENT => {
                let object = self.parent(node);
                !self.is_destructuring_pattern(object)
            }
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::CONSTRUCTOR | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                self.body(node).is_some()
            }
            k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION => {
                self.initializer(node).is_some() || self.kind(self.parent(node)) == k::CATCH_CLAUSE
            }
            _ => false,
        }
    }

    /// `isArrayLiteralOrObjectLiteralDestructuringPattern`
    fn is_destructuring_pattern(&self, node: Node) -> bool {
        if !matches!(self.kind(node), k::ARRAY_LITERAL_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION) {
            return false;
        }
        let parent = self.parent(node);
        if self.kind(parent) == k::BINARY_EXPRESSION && self.child(parent, F::Left) == node && self.operator(parent) == k::EQUALS_TOKEN {
            return true;
        }
        if self.kind(parent) == k::FOR_OF_STATEMENT && self.child(parent, F::Initializer) == node {
            return true;
        }
        let outer = if self.kind(parent) == k::PROPERTY_ASSIGNMENT { self.parent(parent) } else { parent };
        self.is_destructuring_pattern(outer)
    }

    // ---- where the search starts --------------------------------------------------------------

    /// `getAdjustedLocation`: from a keyword to the name it is about.
    pub(crate) fn adjusted_location(&mut self, l: Loc, for_rename: bool) -> Loc {
        match self.adjusted_node(l, for_rename) {
            Some(node) => self.loc_of_node(node),
            None => l,
        }
    }

    fn adjusted_node(&mut self, l: Loc, for_rename: bool) -> Option<Node> {
        let kind = self.kind_of_loc(l);
        let parent = self.parent_of_loc(l);
        if parent.is_none() {
            return None;
        }
        let parent_kind = self.kind(parent);
        let some = |node: Node| node.is_some().then_some(node);
        let declares = {
            let modifier = is_modifier_kind(kind) && (for_rename || kind != k::DEFAULT_KEYWORD);
            if modifier {
                l.keyword.is_none() && self.elements(parent, F::Modifiers).contains(&l.node)
            } else {
                match kind {
                    k::CLASS_KEYWORD => parent_kind == k::CLASS_DECLARATION,
                    k::FUNCTION_KEYWORD => parent_kind == k::FUNCTION_DECLARATION,
                    k::INTERFACE_KEYWORD => parent_kind == k::INTERFACE_DECLARATION,
                    k::ENUM_KEYWORD => parent_kind == k::ENUM_DECLARATION,
                    k::TYPE_KEYWORD => parent_kind == k::TYPE_ALIAS_DECLARATION,
                    k::NAMESPACE_KEYWORD | k::MODULE_KEYWORD => parent_kind == k::MODULE_DECLARATION,
                    k::IMPORT_KEYWORD => parent_kind == k::IMPORT_EQUALS_DECLARATION,
                    k::GET_KEYWORD => parent_kind == k::GET_ACCESSOR,
                    k::SET_KEYWORD => parent_kind == k::SET_ACCESSOR,
                    _ => false,
                }
            }
        };
        if declares {
            if let Some(node) = self.adjusted_declaration(parent, for_rename) {
                return Some(node);
            }
        }
        if matches!(kind, k::VAR_KEYWORD | k::CONST_KEYWORD | k::LET_KEYWORD) && parent_kind == k::VARIABLE_DECLARATION_LIST {
            let declarations = self.elements(parent, F::Declarations);
            if let [only] = declarations[..] {
                let name = self.name(only);
                if self.kind(name) == k::IDENTIFIER {
                    return Some(name);
                }
            }
        }
        if kind == k::TYPE_KEYWORD {
            let type_only = self.tree(parent).node(parent.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
            if parent_kind == k::IMPORT_CLAUSE && type_only {
                let declaration = self.parent(parent);
                if let Some(node) = self.adjusted_import_declaration(declaration, for_rename) {
                    return Some(node);
                }
            }
            if parent_kind == k::EXPORT_DECLARATION && type_only {
                if let Some(node) = self.adjusted_export_declaration(parent, for_rename) {
                    return Some(node);
                }
            }
        }
        if kind == k::AS_KEYWORD {
            let renames = matches!(parent_kind, k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER)
                && self.child(parent, F::PropertyName).is_some()
                || matches!(parent_kind, k::NAMESPACE_IMPORT | k::NAMESPACE_EXPORT);
            if renames {
                return some(self.name(parent));
            }
            if parent_kind == k::EXPORT_DECLARATION {
                let clause = self.child(parent, F::ExportClause);
                if clause.is_some() && self.kind(clause) == k::NAMESPACE_EXPORT {
                    return some(self.name(clause));
                }
            }
        }
        if kind == k::IMPORT_KEYWORD && parent_kind == k::IMPORT_DECLARATION {
            if let Some(node) = self.adjusted_import_declaration(parent, for_rename) {
                return Some(node);
            }
        }
        if kind == k::EXPORT_KEYWORD {
            if parent_kind == k::EXPORT_DECLARATION {
                if let Some(node) = self.adjusted_export_declaration(parent, for_rename) {
                    return Some(node);
                }
            }
            if parent_kind == k::EXPORT_ASSIGNMENT {
                let expression = self.expression(parent);
                return Some(self.skip_outer(expression));
            }
        }
        if kind == k::REQUIRE_KEYWORD && parent_kind == k::EXTERNAL_MODULE_REFERENCE {
            return some(self.expression(parent));
        }
        if kind == k::FROM_KEYWORD && matches!(parent_kind, k::IMPORT_DECLARATION | k::EXPORT_DECLARATION) {
            let specifier = self.child(parent, F::ModuleSpecifier);
            if specifier.is_some() {
                return Some(specifier);
            }
        }
        if matches!(kind, k::EXTENDS_KEYWORD | k::IMPLEMENTS_KEYWORD)
            && parent_kind == k::HERITAGE_CLAUSE
            && self.tree(parent).node(parent.id).aux == u32::from(kind)
        {
            let types = self.elements(parent, F::Types);
            if let [only] = types[..] {
                return Some(self.expression(only));
            }
        }
        if kind == k::EXTENDS_KEYWORD {
            if parent_kind == k::TYPE_PARAMETER {
                let constraint = self.child(parent, F::Constraint);
                if constraint.is_some() && self.kind(constraint) == k::TYPE_REFERENCE {
                    return some(self.child(constraint, F::TypeName));
                }
            }
            if parent_kind == k::CONDITIONAL_TYPE {
                let extends = self.child(parent, F::ExtendsType);
                if self.kind(extends) == k::TYPE_REFERENCE {
                    return some(self.child(extends, F::TypeName));
                }
            }
        }
        if kind == k::INFER_KEYWORD && parent_kind == k::INFER_TYPE {
            let parameter = self.child(parent, F::TypeParameter);
            return some(self.name(parameter));
        }
        if kind == k::IN_KEYWORD && parent_kind == k::TYPE_PARAMETER && self.kind(self.parent(parent)) == k::MAPPED_TYPE {
            return some(self.name(parent));
        }
        if kind == k::KEY_OF_KEYWORD && parent_kind == k::TYPE_OPERATOR && self.tree(parent).node(parent.id).aux == u32::from(kind) {
            let operand = self.child(parent, F::Type);
            if self.kind(operand) == k::TYPE_REFERENCE {
                return some(self.child(operand, F::TypeName));
            }
        }
        if kind == k::READONLY_KEYWORD && parent_kind == k::TYPE_OPERATOR && self.tree(parent).node(parent.id).aux == u32::from(kind) {
            let array = self.child(parent, F::Type);
            if self.kind(array) == k::ARRAY_TYPE {
                let element = self.child(array, F::ElementType);
                if self.kind(element) == k::TYPE_REFERENCE {
                    return some(self.child(element, F::TypeName));
                }
            }
        }
        if for_rename {
            return None;
        }
        let operand_of = matches!(
            (kind, parent_kind),
            (k::NEW_KEYWORD, k::NEW_EXPRESSION)
                | (k::VOID_KEYWORD, k::VOID_EXPRESSION)
                | (k::TYPE_OF_KEYWORD, k::TYPE_OF_EXPRESSION)
                | (k::AWAIT_KEYWORD, k::AWAIT_EXPRESSION)
                | (k::YIELD_KEYWORD, k::YIELD_EXPRESSION)
                | (k::DELETE_KEYWORD, k::DELETE_EXPRESSION)
        );
        if operand_of {
            let expression = self.expression(parent);
            if expression.is_some() {
                return Some(self.skip_outer(expression));
            }
        }
        if matches!(kind, k::IN_KEYWORD | k::INSTANCE_OF_KEYWORD)
            && parent_kind == k::BINARY_EXPRESSION
            && self.operator(parent) == kind
        {
            let right = self.child(parent, F::Right);
            return Some(self.skip_outer(right));
        }
        if kind == k::AS_KEYWORD && parent_kind == k::AS_EXPRESSION {
            let type_node = self.type_node(parent);
            if self.kind(type_node) == k::TYPE_REFERENCE {
                return some(self.child(type_node, F::TypeName));
            }
        }
        if kind == k::IN_KEYWORD && parent_kind == k::FOR_IN_STATEMENT || kind == k::OF_KEYWORD && parent_kind == k::FOR_OF_STATEMENT {
            let expression = self.expression(parent);
            return Some(self.skip_outer(expression));
        }
        None
    }

    fn skip_outer(&self, node: Node) -> Node {
        self.at(node, u::skip_outer_expressions(self.tree(node), node.id, u::outer::ALL))
    }

    fn adjusted_declaration(&mut self, node: Node, for_rename: bool) -> Option<Node> {
        if !for_rename && self.kind(node) == k::CONSTRUCTOR {
            return Some(node);
        }
        let name = self.name(node);
        if name.is_some() {
            return Some(name);
        }
        let kind = self.kind(node);
        if !for_rename && matches!(kind, k::CLASS_DECLARATION | k::FUNCTION_DECLARATION) {
            return self.elements(node, F::Modifiers).into_iter().find(|&m| self.kind(m) == k::DEFAULT_KEYWORD);
        }
        if !for_rename && matches!(kind, k::CLASS_EXPRESSION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
            return Some(node);
        }
        None
    }

    fn adjusted_import_declaration(&mut self, node: Node, for_rename: bool) -> Option<Node> {
        let clause = self.child(node, F::ImportClause);
        if clause.is_some() {
            let name = self.name(clause);
            let bindings = self.child(clause, F::NamedBindings);
            if name.is_some() && bindings.is_some() {
                return None;
            }
            if name.is_some() {
                return Some(name);
            }
            if bindings.is_some() {
                if self.kind(bindings) == k::NAMED_IMPORTS {
                    let elements = self.elements(bindings, F::Elements);
                    return match elements[..] {
                        [only] => Some(self.name(only)),
                        _ => None,
                    };
                } else if self.kind(bindings) == k::NAMESPACE_IMPORT {
                    return Some(self.name(bindings));
                }
            }
        }
        if for_rename {
            return None;
        }
        let specifier = self.child(node, F::ModuleSpecifier);
        specifier.is_some().then_some(specifier)
    }

    fn adjusted_export_declaration(&mut self, node: Node, for_rename: bool) -> Option<Node> {
        let clause = self.child(node, F::ExportClause);
        if clause.is_some() {
            if self.kind(clause) == k::NAMED_EXPORTS {
                let elements = self.elements(clause, F::Elements);
                return match elements[..] {
                    [only] => Some(self.name(only)),
                    _ => None,
                };
            } else if self.kind(clause) == k::NAMESPACE_EXPORT {
                return Some(self.name(clause));
            }
        }
        if for_rename {
            return None;
        }
        let specifier = self.child(node, F::ModuleSpecifier);
        specifier.is_some().then_some(specifier)
    }

    /// `getSymbolAtLocation`, of a node or a token under one.
    fn symbol_at_loc(&mut self, l: Loc) -> SymbolId {
        let Some(keyword) = l.keyword else { return self.get_symbol_at_location(l.node) };
        let node = l.node;
        match keyword {
            k::CONSTRUCTOR_KEYWORD if self.kind(node) == k::CONSTRUCTOR => {
                let class = self.parent(node);
                self.get_symbol_of_declaration(class)
            }
            k::DEFAULT_KEYWORD | k::FUNCTION_KEYWORD | k::EQUALS_GREATER_THAN_TOKEN | k::CLASS_KEYWORD => {
                self.get_symbol_of_declaration(node)
            }
            k::EXPORT_KEYWORD if self.kind(node) == k::EXPORT_ASSIGNMENT => self.node_symbol(node),
            k::IMPORT_KEYWORD | k::NEW_KEYWORD if self.kind(node) == k::META_PROPERTY => {
                let t = self.check_meta_property_keyword(node);
                self.ty(t).symbol
            }
            k::THIS_KEYWORD if self.kind(node) == k::THIS_TYPE => self.get_symbol_at_location(node),
            _ => 0,
        }
    }

    /// `getReferencedSymbolsForNode`, flattened.
    fn referenced_entries(&mut self, location: Loc, files: &[usize], use_: Use) -> Option<Vec<Entry>> {
        let location = match use_ {
            Use::References => self.adjusted_location(location, false),
            Use::Rename => self.adjusted_location(location, true),
            Use::Highlights => location,
        };
        if let Some(groups) = self.special_references(location, files) {
            return Some(groups.into_iter().flat_map(|g| g.entries).collect());
        }
        let symbol = self.symbol_at_loc(location);
        if symbol == 0 {
            let node = location.node;
            if location.keyword.is_none() && matches!(self.kind(node), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
                if let Some(target) = self.referenced_module_file(node) {
                    return Some(self.file_reference_entries(target));
                }
                return Some(self.string_literal_entries(node, files));
            }
            return None;
        }
        let mut state = State {
            files: files.to_vec(),
            use_,
            meaning: meaning::ALL,
            special: Special::None,
            groups: Vec::new(),
            by_symbol: HashMap::default(),
            searched: HashSet::default(),
            seen_re_export: HashSet::default(),
            direct_imports: None,
        };
        if self.atoms.get(self.symbol(symbol).name) == utf16("export=").as_slice() {
            let module = self.symbol(symbol).parent;
            let group = self.module_references_group(module, false, &mut state);
            return Some(group.into_iter().flat_map(|g| g.entries).collect());
        }
        let flags = self.symbol(symbol).flags;
        let source_module = flags & sf::MODULE != 0
            && self.symbol(symbol).declarations.iter().any(|&d| self.kind(d) == k::SOURCE_FILE);
        let mut module_groups = None;
        if source_module {
            module_groups = Some(self.module_file_references(symbol, &mut state));
            if flags & sf::TRANSIENT == 0 {
                return module_groups.map(|groups| groups.into_iter().flat_map(|g| g.entries).collect());
            }
        }
        self.symbol_references(symbol, Some(location), &mut state);
        let mut groups = std::mem::take(&mut state.groups);
        if let Some(mut first) = module_groups {
            first.append(&mut groups);
            groups = self.merged_groups(first);
        }
        Some(groups.into_iter().flat_map(|g| g.entries).collect())
    }

    /// `mergeReferences`
    fn merged_groups(&mut self, groups: Vec<Group>) -> Vec<Group> {
        let mut result: Vec<Group> = Vec::new();
        for group in groups {
            match result.iter_mut().find(|g| group.symbol != 0 && g.symbol == group.symbol) {
                Some(existing) => {
                    existing.entries.extend(group.entries);
                    existing.entries.sort_by_key(|e| (e.file, e.start, e.end));
                }
                None => result.push(group),
            }
        }
        result
    }

    /// The references of a file that is a module, and of what it exports with `export =`.
    fn module_file_references(&mut self, symbol: SymbolId, state: &mut State) -> Vec<Group> {
        let exports = self.symbol(symbol).exports;
        let name = self.atom("export=");
        let export_equals = self.table_get(exports, name);
        let module = self.module_references_group(symbol, export_equals != 0, state);
        let declared_here = self
            .symbol(symbol)
            .declarations
            .iter()
            .any(|&d| self.kind(d) == k::SOURCE_FILE && state.files.contains(&(d.file as usize)));
        if export_equals == 0 || !declared_here {
            return module;
        }
        let target = self.skip_alias_symbol(export_equals);
        self.symbol_references(target, None, state);
        let mut groups = module;
        groups.append(&mut std::mem::take(&mut state.groups));
        state.by_symbol.clear();
        self.merged_groups(groups)
    }

    /// `getReferencedSymbolsForModule`
    fn module_references_group(&mut self, symbol: SymbolId, exclude_import_type_of_export_equals: bool, state: &mut State) -> Vec<Group> {
        let mut entries = Vec::new();
        for file in state.files.clone() {
            for (declaration, specifier) in self.imports_of_file(file) {
                if self.get_symbol_at_location(specifier) != symbol {
                    continue;
                }
                let parent = self.parent(specifier);
                if self.kind(parent) == k::LITERAL_TYPE {
                    let import_type = self.parent(parent);
                    if exclude_import_type_of_export_equals && self.child(import_type, F::Qualifier).is_none() {
                        continue;
                    }
                }
                let _ = declaration;
                entries.push(self.entry_at_node(specifier));
            }
        }
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) == k::MODULE_DECLARATION && state.files.contains(&(declaration.file as usize)) {
                let name = self.name(declaration);
                entries.push(self.entry_at_node(name));
            }
        }
        let exports = self.symbol(symbol).exports;
        let name = self.atom("export=");
        let exported = self.table_get(exports, name);
        if exported != 0 {
            for declaration in self.symbol(exported).declarations.clone() {
                if !state.files.contains(&(declaration.file as usize)) {
                    continue;
                }
                if self.kind(declaration) == k::BINARY_EXPRESSION {
                    let left = self.child(declaration, F::Left);
                    if self.kind(left) == k::PROPERTY_ACCESS_EXPRESSION {
                        let object = self.expression(left);
                        entries.push(self.node_entry(object));
                        continue;
                    }
                }
                if self.kind(declaration) == k::EXPORT_ASSIGNMENT {
                    let start = self.pos(declaration);
                    let export = self.loc_of_token(declaration, k::EXPORT_KEYWORD, start);
                    entries.push(self.entry_of(export));
                    continue;
                }
                let name = self.name_of_declaration(declaration);
                let node = if name.is_some() { name } else { declaration };
                entries.push(self.node_entry(node));
            }
        }
        if entries.is_empty() {
            Vec::new()
        } else {
            vec![Group { symbol, entries }]
        }
    }

    /// The file a module specifier that names no module is resolved to.
    fn referenced_module_file(&mut self, node: Node) -> Option<usize> {
        let source = &self.program.files[node.file as usize];
        if !source.imports.contains(&node.id) {
            return None;
        }
        // `isModuleSpecifierLike`: not the specifier of `export ... from`.
        if matches!(self.kind(self.parent(node)), k::EXPORT_DECLARATION | k::LITERAL_TYPE) {
            return None;
        }
        let name = self.string_of(node);
        self.program.files[node.file as usize].resolved_imports.get(&name).copied()
    }

    /// `getReferencesForNonModule`: the specifiers that brought a script file into the program.
    fn file_reference_entries(&mut self, target: usize) -> Vec<Entry> {
        let mut entries = Vec::new();
        for file in 0..self.program.files.len() {
            for (_, specifier) in self.imports_of_file(file) {
                let name = self.string_of(specifier);
                if self.program.files[file].resolved_imports.get(&name) == Some(&target) {
                    // The span of the reference itself, quotes included.
                    let location = self.loc_of_node(specifier);
                    entries.push(Entry { file: specifier.file, start: location.start, end: location.end, write: false });
                }
            }
        }
        entries
    }

    // ---- keywords, labels and `this` ------------------------------------------------------------

    /// `getReferencedSymbolsSpecial`: `None` when the location is none of these, or nothing is
    /// found that way, and it is then searched for as a symbol.
    fn special_references(&mut self, l: Loc, files: &[usize]) -> Option<Vec<Group>> {
        let kind = self.kind_of_loc(l);
        let parent = self.parent_of_loc(l);
        let group = |entries: Vec<Entry>| Some(vec![Group { symbol: 0, entries }]);
        if super::completions::is_type_keyword(kind) {
            if kind == k::VOID_KEYWORD && self.kind(parent) == k::VOID_EXPRESSION {
                return None;
            }
            if kind == k::READONLY_KEYWORD && !self.is_readonly_type_operator(l) {
                return None;
            }
            let entries = self.keyword_entries(files, kind);
            return if entries.is_empty() { None } else { group(entries) };
        }
        if parent.is_some()
            && self.kind(parent) == k::META_PROPERTY
            && self.tree(parent).node(parent.id).aux == u32::from(k::IMPORT_KEYWORD)
            && l.keyword.is_none()
            && self.name(parent) == l.node
            && self.text_u16(l.node) == utf16("meta").as_slice()
        {
            let entries = self.import_meta_entries(files);
            return if entries.is_empty() { None } else { group(entries) };
        }
        if kind == k::STATIC_KEYWORD && self.kind(parent) == k::CLASS_STATIC_BLOCK_DECLARATION {
            let entry = self.entry_of(l);
            return group(vec![entry]);
        }
        if kind == k::IDENTIFIER && l.keyword.is_none() {
            if matches!(self.kind(parent), k::BREAK_STATEMENT | k::CONTINUE_STATEMENT) && self.child(parent, F::Label) == l.node {
                let text = self.text(l.node);
                let target = self.target_label(parent, text);
                return match target {
                    Some(label) => {
                        let statement = self.parent(label);
                        let entries = self.label_entries(statement, label);
                        group(entries)
                    }
                    None => None,
                };
            }
            if self.kind(parent) == k::LABELED_STATEMENT && self.child(parent, F::Label) == l.node {
                let entries = self.label_entries(parent, l.node);
                return group(entries);
            }
        }
        if self.is_this(l) {
            return self.this_references(l, files);
        }
        if kind == k::SUPER_KEYWORD {
            return self.super_references(l);
        }
        None
    }

    fn is_readonly_type_operator(&self, l: Loc) -> bool {
        let parent = self.parent_of_loc(l);
        self.kind(parent) == k::TYPE_OPERATOR && self.tree(parent).node(parent.id).aux == u32::from(k::READONLY_KEYWORD)
    }

    fn is_this(&self, l: Loc) -> bool {
        match self.kind_of_loc(l) {
            k::THIS_KEYWORD => true,
            k::IDENTIFIER => {
                self.atoms.get(self.text(l.node)) == utf16("this").as_slice() && self.kind(self.parent_of_loc(l)) == k::PARAMETER
            }
            _ => false,
        }
    }

    /// Every place a word occurs on its own in part of a file.
    fn word_positions(&self, file: usize, word: &[u16], from: usize, to: usize) -> Vec<usize> {
        let text = &self.program.files[file].text;
        let mut positions = Vec::new();
        if word.is_empty() {
            return positions;
        }
        let part = |c: u16| chars::is_identifier_part(i32::from(c), 99);
        let mut i = from;
        while i + word.len() <= text.len() {
            if i > to {
                break;
            }
            if text[i] == word[0] && text[i..i + word.len()] == *word {
                let end = i + word.len();
                if (i == 0 || !part(text[i - 1])) && (end == text.len() || !part(text[end])) {
                    positions.push(i);
                }
                i += word.len() + 1;
            } else {
                i += 1;
            }
        }
        positions
    }

    /// The names and keywords that could be a word, in a container.
    fn word_locations(&mut self, file: usize, word: &[u16], container: Node) -> Vec<Loc> {
        let (from, to) = if self.kind(container) == k::SOURCE_FILE {
            (0, self.program.files[file].text.len())
        } else {
            (self.pos(container) as usize, self.end(container) as usize)
        };
        let positions = self.word_positions(file, word, from, to);
        if positions.is_empty() {
            return Vec::new();
        }
        self.locations_at(file, &positions).into_iter().flatten().collect()
    }

    /// `node.text`: a name as written, without the underscore its escaped form adds.
    pub(crate) fn written_text(&self, node: Node) -> &'p [u16] {
        let text = self.text_u16(node);
        if matches!(self.kind(node), k::IDENTIFIER | k::PRIVATE_IDENTIFIER) && text.starts_with(&[95, 95, 95]) {
            &text[1..]
        } else {
            text
        }
    }

    fn root_of(&self, file: usize) -> Node {
        Node { file: file as u32, id: self.program.files[file].tree.root }
    }

    fn keyword_entries(&mut self, files: &[usize], keyword: u16) -> Vec<Entry> {
        let word = utf16(ferroedit_ts_syntax::scanner::token_to_string(keyword));
        let mut entries = Vec::new();
        for &file in files {
            for location in self.word_locations(file, &word, self.root_of(file)) {
                if self.kind_of_loc(location) == keyword
                    && (keyword != k::READONLY_KEYWORD || self.is_readonly_type_operator(location))
                {
                    entries.push(self.entry_of(location));
                }
            }
        }
        entries
    }

    fn import_meta_entries(&mut self, files: &[usize]) -> Vec<Entry> {
        let mut entries = Vec::new();
        for &file in files {
            for location in self.word_locations(file, &utf16("meta"), self.root_of(file)) {
                let parent = self.parent_of_loc(location);
                if self.kind(parent) == k::META_PROPERTY && self.tree(parent).node(parent.id).aux == u32::from(k::IMPORT_KEYWORD) {
                    entries.push(self.node_entry(parent));
                }
            }
        }
        entries
    }

    fn target_label(&self, mut node: Node, text: ferroedit_ts_syntax::ast::Atom) -> Option<Node> {
        while node.is_some() {
            if self.kind(node) == k::LABELED_STATEMENT {
                let label = self.child(node, F::Label);
                if self.text(label) == text {
                    return Some(label);
                }
            }
            node = self.parent(node);
        }
        None
    }

    fn label_entries(&mut self, container: Node, target: Node) -> Vec<Entry> {
        let word = self.written_text(target).to_vec();
        let text = self.text(target);
        let mut entries = Vec::new();
        for location in self.word_locations(container.file as usize, &word, container) {
            if location.keyword.is_some() {
                continue;
            }
            let node = location.node;
            let parent = self.parent(node);
            let jump = self.kind(node) == k::IDENTIFIER
                && matches!(self.kind(parent), k::BREAK_STATEMENT | k::CONTINUE_STATEMENT)
                && self.child(parent, F::Label) == node;
            if node == target || jump && self.target_label(parent, text) == Some(target) {
                entries.push(self.entry_of(location));
            }
        }
        entries
    }

    fn this_references(&mut self, l: Loc, files: &[usize]) -> Option<Vec<Group>> {
        let start = l.node;
        let mut space = self.at(start, u::this_container(self.tree(start), start.id, false, false));
        let mut statics = mf::STATIC;
        match self.kind(space) {
            k::METHOD_DECLARATION | k::METHOD_SIGNATURE | k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::CONSTRUCTOR | k::GET_ACCESSOR
            | k::SET_ACCESSOR => {
                statics &= u::effective_modifier_flags(self.tree(space), space.id);
                space = self.parent(space);
            }
            k::SOURCE_FILE => {
                let parameter_name = self.kind_of_loc(l) == k::IDENTIFIER && {
                    let parent = self.parent_of_loc(l);
                    self.kind(parent) == k::PARAMETER && self.name(parent) == start
                };
                if self.is_external_module(space.file) || parameter_name {
                    return None;
                }
            }
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => {}
            _ => return None,
        }
        let global = self.kind(space) == k::SOURCE_FILE;
        let search: Vec<usize> = if global { files.to_vec() } else { vec![space.file as usize] };
        let space_kind = self.kind(space);
        let object_method = matches!(space_kind, k::METHOD_DECLARATION | k::METHOD_SIGNATURE);
        let space_symbol = self.node_symbol(space);
        let mut entries = Vec::new();
        let mut this_parameter = None;
        for file in search {
            let container_node = if global { self.root_of(file) } else { space };
            for location in self.word_locations(file, &utf16("this"), container_node) {
                if !self.is_this(location) {
                    continue;
                }
                let node = location.node;
                let container = self.at(node, u::this_container(self.tree(node), node.id, false, false));
                let symbol = self.node_symbol(container);
                let matches = match space_kind {
                    k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION => space_symbol == symbol,
                    _ if object_method => space_symbol == symbol,
                    k::CLASS_EXPRESSION | k::CLASS_DECLARATION | k::OBJECT_LITERAL_EXPRESSION => {
                        let parent = self.parent(container);
                        parent.is_some()
                            && self.node_symbol(parent) != 0
                            && space_symbol == self.node_symbol(parent)
                            && u::is_static(self.tree(container), container.id) == (statics != 0)
                    }
                    k::SOURCE_FILE => {
                        self.kind(container) == k::SOURCE_FILE && !self.is_external_module(container.file) && {
                            let parent = self.parent_of_loc(location);
                            !(self.kind_of_loc(location) == k::IDENTIFIER && self.kind(parent) == k::PARAMETER && self.name(parent) == node)
                        }
                    }
                    _ => false,
                };
                if matches {
                    let entry = self.node_entry_of_loc(location);
                    if this_parameter.is_none() && self.kind(self.parent_of_loc(location)) == k::PARAMETER {
                        this_parameter = Some(entry);
                    }
                    entries.push(entry);
                }
            }
        }
        Some(vec![Group { symbol: 0, entries }])
    }

    fn node_entry_of_loc(&mut self, l: Loc) -> Entry {
        if l.keyword.is_some() {
            self.entry_of(l)
        } else {
            self.node_entry(l.node)
        }
    }

    fn super_references(&mut self, l: Loc) -> Option<Vec<Group>> {
        let start = l.node;
        let mut space = self.super_container(start, false);
        if space.is_none() {
            return None;
        }
        let mut statics = mf::STATIC;
        match self.kind(space) {
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::METHOD_DECLARATION | k::METHOD_SIGNATURE | k::CONSTRUCTOR
            | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                statics &= u::effective_modifier_flags(self.tree(space), space.id);
                space = self.parent(space);
            }
            _ => return None,
        }
        let symbol = self.node_symbol(space);
        let mut entries = Vec::new();
        for location in self.word_locations(space.file as usize, &utf16("super"), space) {
            if self.kind_of_loc(location) != k::SUPER_KEYWORD {
                continue;
            }
            let container = self.super_container(location.node, false);
            if container.is_some()
                && u::is_static(self.tree(container), container.id) == (statics != 0)
                && self.node_symbol(self.parent(container)) == symbol
            {
                entries.push(self.node_entry_of_loc(location));
            }
        }
        Some(vec![Group { symbol, entries }])
    }

    // ---- symbols -------------------------------------------------------------------------------

    /// `getReferencedSymbolsForSymbol`
    fn symbol_references(&mut self, original: SymbolId, location: Option<Loc>, state: &mut State) {
        let symbol = match location {
            Some(l) => {
                let skipped = self.skip_past_export_specifier_or_union(original, l, state.use_);
                if skipped != 0 { skipped } else { original }
            }
            None => original,
        };
        state.meaning = match location {
            Some(l) if state.use_ != Use::Rename => self.intersecting_meaning(l, symbol),
            _ => meaning::ALL,
        };
        state.special = match location {
            Some(l) => self.special_search_kind(l),
            None => Special::None,
        };
        let export_specifier = self
            .symbol(symbol)
            .declarations
            .iter()
            .copied()
            .find(|&d| self.kind(d) == k::EXPORT_SPECIFIER);
        // Renaming writes no prefixes or suffixes, so an export specifier is searched from.
        if let Some(specifier) = export_specifier.filter(|_| false) {
            let _ = specifier;
        }
        if let Some(l) = location {
            if self.kind_of_loc(l) == k::DEFAULT_KEYWORD
                && self.atoms.get(self.symbol(symbol).name) == utf16("default").as_slice()
                && self.symbol(symbol).parent != 0
            {
                self.add_reference(l, symbol, state);
                let module = self.symbol(symbol).parent;
                self.search_for_imports_of_export(l, symbol, ExportInfo { module, kind: ExportKind::Default }, state);
                return;
            }
        }
        let all = match location {
            Some(l) => self.search_symbol_set(symbol, l, state.use_ == Use::Rename),
            None => vec![symbol],
        };
        let search = self.create_search(symbol, None, None, all);
        self.references_in_container_or_files(symbol, state, &search);
    }

    fn create_search(&mut self, symbol: SymbolId, coming_from: Option<ImportExport>, text: Option<Vec<u16>>, all: Vec<SymbolId>) -> Search {
        let text = text.unwrap_or_else(|| {
            let mut named = self.get_local_symbol_for_export_default(symbol);
            if named == 0 {
                named = self.non_module_symbol_of_merged_module(symbol);
            }
            if named == 0 {
                named = symbol;
            }
            let name = self.symbol_name(named);
            strip_quotes(&name)
        });
        Search { symbol, coming_from, text, all }
    }

    fn non_module_symbol_of_merged_module(&mut self, symbol: SymbolId) -> SymbolId {
        if self.symbol(symbol).flags & (sf::MODULE | sf::TRANSIENT) == 0 {
            return 0;
        }
        let declaration = self
            .symbol(symbol)
            .declarations
            .iter()
            .copied()
            .find(|&d| !matches!(self.kind(d), k::SOURCE_FILE | k::MODULE_DECLARATION));
        declaration.map_or(0, |d| self.node_symbol(d))
    }

    fn special_search_kind(&mut self, l: Loc) -> Special {
        match self.kind_of_loc(l) {
            k::CONSTRUCTOR | k::CONSTRUCTOR_KEYWORD => Special::Constructor,
            k::IDENTIFIER if matches!(self.kind(self.parent_of_loc(l)), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) => Special::Class,
            _ => Special::None,
        }
    }

    fn skip_past_export_specifier_or_union(&mut self, symbol: SymbolId, l: Loc, use_: Use) -> SymbolId {
        let parent = self.parent_of_loc(l);
        if self.kind(parent) == k::EXPORT_SPECIFIER && l.keyword.is_none() {
            let _ = use_;
            return self.local_symbol_for_export_specifier(l.node, symbol, parent);
        }
        for declaration in self.symbol(symbol).declarations.clone() {
            let literal = self.parent(declaration);
            if literal.is_some() && self.kind(literal) == k::TYPE_LITERAL {
                let union = self.parent(literal);
                if self.kind(union) == k::UNION_TYPE {
                    let t = self.get_type_from_type_node(union);
                    let name = self.symbol(symbol).name;
                    return self.get_property_of_type(t, name);
                }
            }
        }
        0
    }

    fn intersecting_meaning(&mut self, l: Loc, symbol: SymbolId) -> u32 {
        let mut meaning = self.meaning_of_loc(l);
        loop {
            let last = meaning;
            for declaration in self.symbol(symbol).declarations.clone() {
                let declared = self.meaning_from_declaration(declaration);
                if declared & meaning != 0 {
                    meaning |= declared;
                }
            }
            if meaning == last {
                return meaning;
            }
        }
    }

    fn meaning_of_loc(&mut self, l: Loc) -> u32 {
        let l = self.adjusted_location(l, false);
        if l.keyword.is_some() {
            return if self.kind(l.node) == k::THIS_TYPE { meaning::TYPE } else { meaning::VALUE };
        }
        self.meaning_from_location(l.node)
    }

    fn references_in_container_or_files(&mut self, symbol: SymbolId, state: &mut State, search: &Search) {
        match self.symbol_scope(symbol) {
            Some(scope) => {
                let add = !(self.kind(scope) == k::SOURCE_FILE && !state.files.contains(&(scope.file as usize)));
                self.references_in_container(scope, search, state, add);
            }
            None => {
                for file in state.files.clone() {
                    let root = self.root_of(file);
                    if self.has_name(root, &search.text) {
                        self.references_in_container(root, search, state, true);
                    }
                }
            }
        }
    }

    /// Whether `getNameTable` of the file holds the name: only such a file is searched. A number
    /// that only names a type's property is not in the table.
    fn has_name(&self, node: Node, text: &[u16]) -> bool {
        let named = match self.kind(node) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER => !self.is_js_doc_tag_name(node),
            k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL => self.is_literal_a_name(node),
            _ => false,
        };
        if named && self.written_text(node) == text {
            return true;
        }
        for &doc in self.tree(node).js_doc(node.id) {
            if self.has_name(self.at(node, doc), text) {
                return true;
            }
        }
        self.tree(node).for_each_child(node.id, &mut |child| self.has_name(self.at(node, child), text))
    }

    fn is_js_doc_tag_name(&self, node: Node) -> bool {
        let parent = self.parent(node);
        parent.is_some()
            && (k::JS_DOC_TAG..=k::JS_DOC_IMPORT_TAG).contains(&self.kind(parent))
            && self.child(parent, F::TagName) == node
    }

    /// `literalIsName`
    fn is_literal_a_name(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.is_declaration_name_node(node)
            || self.kind(parent) == k::EXTERNAL_MODULE_REFERENCE
            || self.kind(parent) == k::ELEMENT_ACCESS_EXPRESSION && self.child(parent, F::ArgumentExpression) == node
            || self.is_literal_computed_property_declaration_name(node)
    }

    /// `getSymbolScope`: the one place every reference to a symbol must be in.
    fn symbol_scope(&mut self, symbol: SymbolId) -> Option<Node> {
        let value = self.symbol(symbol).value_declaration;
        let flags = self.symbol(symbol).flags;
        let parent = self.symbol(symbol).parent;
        if value.is_some() && matches!(self.kind(value), k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION) {
            return Some(value);
        }
        let declarations = self.symbol(symbol).declarations.to_vec();
        if declarations.is_empty() {
            return None;
        }
        if flags & (sf::PROPERTY | sf::METHOD) != 0 {
            let private = declarations.iter().copied().find(|&d| {
                u::effective_modifier_flags(self.tree(d), d.id) & mf::PRIVATE != 0
                    || self.is_private_identifier_class_element_declaration(d)
            })?;
            let mut class = self.parent(private);
            while class.is_some() && self.kind(class) != k::CLASS_DECLARATION {
                class = self.parent(class);
            }
            return class.is_some().then_some(class);
        }
        if declarations.iter().any(|&d| self.is_object_binding_element_without_property_name(d)) {
            return None;
        }
        let exposed = parent != 0 && flags & sf::TYPE_PARAMETER == 0;
        if exposed && !(self.is_external_module_symbol(parent) && self.symbol(parent).global_exports == 0) {
            return None;
        }
        let mut scope = Node::NONE;
        for &declaration in &declarations {
            let container = self.container_node(declaration);
            if scope.is_some() && scope != container {
                return None;
            }
            if container.is_none() || self.kind(container) == k::SOURCE_FILE && !self.is_external_or_common_js_module(container.file) {
                return None;
            }
            scope = container;
            if self.kind(scope) == k::FUNCTION_EXPRESSION {
                // Its comment, on the statement around it, may name what is inside.
                loop {
                    let next = u::next_js_doc_comment_location(self.tree(scope), scope.id);
                    if next == 0 {
                        break;
                    }
                    scope = self.at(scope, next);
                }
            }
        }
        if scope.is_none() {
            return None;
        }
        Some(if exposed { self.root_of(scope.file as usize) } else { scope })
    }

    fn is_external_module_symbol(&self, symbol: SymbolId) -> bool {
        let data = self.symbol(symbol);
        data.flags & sf::MODULE != 0 && self.atoms.get(data.name).first() == Some(&u16::from(b'"'))
    }

    fn is_object_binding_element_without_property_name(&self, node: Node) -> bool {
        self.kind(node) == k::BINDING_ELEMENT
            && self.kind(self.parent(node)) == k::OBJECT_BINDING_PATTERN
            && self.child(node, F::PropertyName).is_none()
    }

    fn references_in_container(&mut self, container: Node, search: &Search, state: &mut State, add: bool) {
        let file = container.file;
        let mut any_new = false;
        for &symbol in &search.all {
            any_new = state.searched.insert((file, symbol)) || any_new;
        }
        if !any_new {
            return;
        }
        let (from, to) = if self.kind(container) == k::SOURCE_FILE {
            (0, self.program.files[file as usize].text.len())
        } else {
            (self.pos(container) as usize, self.end(container) as usize)
        };
        let positions = self.word_positions(file as usize, &search.text, from, to);
        if positions.is_empty() {
            return;
        }
        for location in self.locations_at(file as usize, &positions) {
            if let Some(location) = location {
                self.reference_at_location(location, search, state, add);
            }
        }
    }

    fn is_valid_reference_position(&mut self, l: Loc, name: &[u16]) -> bool {
        if let Some(keyword) = l.keyword {
            return keyword == k::DEFAULT_KEYWORD && name.len() == 7;
        }
        let node = l.node;
        match self.kind(node) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER => self.written_text(node).len() == name.len(),
            k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::STRING_LITERAL => {
                let parent = self.parent(node);
                self.text_u16(node).len() == name.len()
                    && (self.is_literal_name_of_property_or_index(node)
                        || self.kind(parent) == k::MODULE_DECLARATION && self.name(parent) == node
                        || self.is_external_module_import_equals_expression(node)
                        || self.kind(parent) == k::CALL_EXPRESSION
                            && u::is_bindable_object_define_property_call(self.tree(parent), parent.id)
                            && self.elements(parent, F::Arguments).get(1) == Some(&node)
                        || matches!(self.kind(parent), k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER))
            }
            k::NUMERIC_LITERAL => self.is_literal_name_of_property_or_index(node) && self.text_u16(node).len() == name.len(),
            k::DEFAULT_KEYWORD => name.len() == 7,
            _ => false,
        }
    }

    fn is_literal_name_of_property_or_index(&self, node: Node) -> bool {
        let parent = self.parent(node);
        match self.kind(parent) {
            k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::PROPERTY_ASSIGNMENT
            | k::ENUM_MEMBER
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::MODULE_DECLARATION => self.name_of_declaration(parent) == node,
            k::ELEMENT_ACCESS_EXPRESSION => self.child(parent, F::ArgumentExpression) == node,
            k::COMPUTED_PROPERTY_NAME => true,
            k::LITERAL_TYPE => self.kind(self.parent(parent)) == k::INDEXED_ACCESS_TYPE,
            _ => false,
        }
    }

    fn is_external_module_import_equals_expression(&self, node: Node) -> bool {
        let reference = self.parent(node);
        reference.is_some() && self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE && self.expression(reference) == node
    }

    /// `getReferencesAtLocation`
    fn reference_at_location(&mut self, l: Loc, search: &Search, state: &mut State, add: bool) {
        if !self.is_valid_reference_position(l, &search.text) {
            return;
        }
        if self.meaning_of_loc(l) & state.meaning == 0 {
            return;
        }
        let symbol = self.symbol_at_loc(l);
        if symbol == 0 {
            return;
        }
        let parent = self.parent_of_loc(l);
        let parent_kind = self.kind(parent);
        if parent_kind == k::IMPORT_SPECIFIER && l.keyword.is_none() && self.child(parent, F::PropertyName) == l.node {
            return;
        }
        if parent_kind == k::EXPORT_SPECIFIER && l.keyword.is_none() {
            self.references_at_export_specifier(l, symbol, parent, search, state, add);
            return;
        }
        let Some(related) = self.related_symbol(search, symbol, l, state.use_) else {
            self.shorthand_reference(symbol, search, state);
            return;
        };
        match state.special {
            Special::None => {
                if add {
                    self.add_reference(l, related, state);
                }
            }
            Special::Constructor => self.constructor_references(l, search, state),
            Special::Class => self.class_static_this_references(l, search, state),
        }
        self.import_or_export_references(l, symbol, search, state);
    }

    fn adder(&mut self, symbol: SymbolId, state: &mut State) -> usize {
        match state.by_symbol.get(&symbol) {
            Some(&index) => index,
            None => {
                state.groups.push(Group { symbol, entries: Vec::new() });
                state.by_symbol.insert(symbol, state.groups.len() - 1);
                state.groups.len() - 1
            }
        }
    }

    fn add_entry(&mut self, symbol: SymbolId, entry: Entry, state: &mut State) {
        let index = self.adder(symbol, state);
        state.groups[index].entries.push(entry);
    }

    fn add_reference(&mut self, l: Loc, symbol: SymbolId, state: &mut State) {
        if state.use_ == Use::Rename && self.kind_of_loc(l) == k::DEFAULT_KEYWORD {
            return;
        }
        let entry = self.node_entry_of_loc(l);
        self.add_entry(symbol, entry, state);
    }

    fn references_at_export_specifier(&mut self, l: Loc, symbol: SymbolId, specifier: Node, search: &Search, state: &mut State, add: bool) {
        let property = self.child(specifier, F::PropertyName);
        let name = self.name(specifier);
        let declaration = self.parent(self.parent(specifier));
        let module_specifier = self.child(declaration, F::ModuleSpecifier);
        let local = self.local_symbol_for_export_specifier(l.node, symbol, specifier);
        if !search.all.contains(&local) {
            return;
        }
        let is_default = |c: &Self, n: Node| n.is_some() && c.module_export_name(n) == utf16("default");
        let mut add_local = false;
        if property.is_none() {
            add_local = !(state.use_ == Use::Rename && is_default(self, name));
        } else if l.node == property {
            add_local = module_specifier.is_none();
            if add && state.use_ != Use::Rename && state.seen_re_export.insert(name) {
                let exported = self.node_symbol(specifier);
                let location = self.loc_of_node(name);
                self.add_reference(location, exported, state);
            }
        } else if state.seen_re_export.insert(l.node) {
            add_local = true;
        }
        if add_local && add {
            self.add_reference(l, local, state);
        }
        let kind = if is_default(self, l.node) || is_default(self, name) { ExportKind::Default } else { ExportKind::Named };
        let exported = self.node_symbol(specifier);
        if let Some(info) = self.export_info(exported, kind) {
            self.search_for_imports_of_export(l, exported, info, state);
        }
        if search.coming_from != Some(ImportExport::Export) && module_specifier.is_some() && property.is_none() {
            let imported = self.export_specifier_local_target(specifier);
            if imported != 0 {
                self.search_for_imported_symbol(imported, state);
            }
        }
    }

    fn module_export_name(&self, node: Node) -> Vec<u16> {
        self.text_u16(node).to_vec()
    }

    fn local_symbol_for_export_specifier(&mut self, location: Node, symbol: SymbolId, specifier: Node) -> SymbolId {
        let property = self.child(specifier, F::PropertyName);
        let aliased = if property.is_some() {
            property == location
        } else {
            let declaration = self.parent(self.parent(specifier));
            self.child(declaration, F::ModuleSpecifier).is_none()
        };
        if aliased {
            let target = self.export_specifier_local_target(specifier);
            if target != 0 {
                return target;
            }
        }
        symbol
    }

    /// `getExportSpecifierLocalTargetSymbol`
    pub(crate) fn export_specifier_local_target(&mut self, specifier: Node) -> SymbolId {
        let property = self.child(specifier, F::PropertyName);
        let name = if property.is_some() { property } else { self.name(specifier) };
        let declaration = self.parent(self.parent(specifier));
        if self.child(declaration, F::ModuleSpecifier).is_some() {
            return self.get_external_module_member(declaration, specifier, false);
        }
        if self.kind(name) == k::STRING_LITERAL {
            return 0;
        }
        self.resolve_entity_name(name, sf::VALUE | sf::TYPE | sf::NAMESPACE | sf::ALIAS, true, false, Node::NONE)
    }

    pub(crate) fn shorthand_value_symbol(&mut self, declaration: Node) -> SymbolId {
        if declaration.is_none() || self.kind(declaration) != k::SHORTHAND_PROPERTY_ASSIGNMENT {
            return 0;
        }
        let name = self.name(declaration);
        self.resolve_entity_name(name, sf::VALUE | sf::ALIAS, true, false, Node::NONE)
    }

    fn shorthand_reference(&mut self, symbol: SymbolId, search: &Search, state: &mut State) {
        let value = self.symbol(symbol).value_declaration;
        let shorthand = self.shorthand_value_symbol(value);
        if value.is_none() {
            return;
        }
        let name = self.name_of_declaration(value);
        if self.symbol(symbol).flags & sf::TRANSIENT == 0 && name.is_some() && shorthand != 0 && search.all.contains(&shorthand) {
            let location = self.loc_of_node(name);
            self.add_reference(location, shorthand, state);
        }
    }

    // ---- related symbols ------------------------------------------------------------------------

    /// `populateSearchSymbolSet`
    fn search_symbol_set(&mut self, symbol: SymbolId, location: Loc, rename: bool) -> Vec<SymbolId> {
        let mut result = Vec::new();
        let statics = self.is_static_symbol(symbol);
        self.for_each_related_symbol(symbol, location, rename, true, &mut |c, sym, root, base| {
            let base = base.filter(|&b| c.is_static_symbol(b) == statics);
            result.push(base.or(root).unwrap_or(sym));
            None
        });
        result
    }

    fn related_symbol(&mut self, search: &Search, symbol: SymbolId, location: Loc, use_: Use) -> Option<SymbolId> {
        let statics = self.is_static_symbol(symbol);
        self.for_each_related_symbol(symbol, location, false, use_ != Use::Rename, &mut |c, sym, root, base| {
            let base = base.filter(|&b| c.is_static_symbol(b) == statics);
            let checked = base.or(root).unwrap_or(sym);
            search.all.contains(&checked).then(|| match root {
                Some(root) if c.symbol(sym).check_flags & crate::generated::flags::check_flags::SYNTHETIC == 0 => root,
                _ => sym,
            })
        })
    }

    fn is_static_symbol(&mut self, symbol: SymbolId) -> bool {
        let value = self.symbol(symbol).value_declaration;
        value.is_some() && u::effective_modifier_flags(self.tree(value), value.id) & mf::STATIC != 0
    }

    /// `forEachRelatedSymbol`: the symbols a name could also stand for, until the callback answers.
    fn for_each_related_symbol(
        &mut self,
        symbol: SymbolId,
        location: Loc,
        for_rename_set: bool,
        only_binding_element_at_location: bool,
        callback: &mut dyn FnMut(&mut Self, SymbolId, Option<SymbolId>, Option<SymbolId>) -> Option<SymbolId>,
    ) -> Option<SymbolId> {
        let node = location.node;
        let element = if location.keyword.is_none() { self.containing_object_literal_element(node) } else { Node::NONE };
        if element.is_some() && matches!(self.kind(self.parent(element)), k::OBJECT_LITERAL_EXPRESSION | k::JSX_ATTRIBUTES) {
            let parent = self.parent(node);
            let shorthand = self.shorthand_value_symbol(parent);
            if shorthand != 0 && for_rename_set {
                return callback(self, shorthand, None, None);
            }
            let literal = self.parent(element);
            if let Some(contextual) = self.contextual_type_for_service(literal, 0) {
                for found in self.property_symbols_from_contextual_type_ex(element, contextual, true) {
                    if let Some(result) = self.from_root(found, callback) {
                        return Some(result);
                    }
                }
            }
            let grand_parent = self.parent(parent);
            if self.is_destructuring_pattern(grand_parent) {
                if let Some(t) = self.type_of_assignment_pattern(grand_parent) {
                    let text = self.text(node);
                    let property = self.get_property_of_type(t, text);
                    if property != 0 {
                        if let Some(result) = callback(self, property, None, None) {
                            return Some(result);
                        }
                    }
                }
            }
            if shorthand != 0 {
                if let Some(result) = callback(self, shorthand, None, None) {
                    return Some(result);
                }
            }
        }
        let parent = self.parent_of_loc(location);
        if parent.is_some() && self.kind(parent) == k::NAMESPACE_EXPORT_DECLARATION {
            let aliased = self.resolve_alias(symbol);
            let target = self.get_merged_symbol(aliased);
            if aliased != target {
                if let Some(result) = callback(self, target, None, None) {
                    return Some(result);
                }
            }
        }
        if let Some(result) = self.from_root(symbol, callback) {
            return Some(result);
        }
        let value = self.symbol(symbol).value_declaration;
        if value.is_some() && u::is_parameter_property_declaration(self.tree(value), value.id, self.parent(value).id) {
            let name = self.symbol(symbol).name;
            let constructor = self.parent(value);
            let class = self.parent(constructor);
            let locals = self.node_locals(constructor);
            let parameter = self.get_symbol(locals, name, sf::VALUE);
            let class = self.node_symbol(class);
            let members = self.symbol(class).members;
            let property = self.get_symbol(members, name, sf::VALUE);
            let other = if self.symbol(symbol).flags & sf::FUNCTION_SCOPED_VARIABLE != 0 { property } else { parameter };
            return if other != 0 { self.from_root(other, callback) } else { None };
        }
        let export_specifier = self.symbol(symbol).declarations.iter().copied().find(|&d| self.kind(d) == k::EXPORT_SPECIFIER);
        let without_property = export_specifier.is_some_and(|s| self.child(s, F::PropertyName).is_none());
        if !for_rename_set || without_property {
            if let Some(specifier) = export_specifier {
                let local = self.export_specifier_local_target(specifier);
                if local != 0 {
                    if let Some(result) = callback(self, local, None, None) {
                        return Some(result);
                    }
                }
            }
        }
        if !for_rename_set {
            let binding = if only_binding_element_at_location {
                if parent.is_some() && self.is_object_binding_element_without_property_name(parent) {
                    self.property_symbol_from_binding_element(parent)
                } else {
                    0
                }
            } else {
                self.binding_property_symbol(symbol)
            };
            return if binding != 0 { self.from_root(binding, callback) } else { None };
        }
        if only_binding_element_at_location {
            let binding = self.binding_property_symbol(symbol);
            return if binding != 0 { self.from_root(binding, callback) } else { None };
        }
        None
    }

    fn binding_property_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        let element = self.symbol(symbol).declarations.iter().copied().find(|&d| self.kind(d) == k::BINDING_ELEMENT);
        match element {
            Some(element) if self.is_object_binding_element_without_property_name(element) => {
                self.property_symbol_from_binding_element(element)
            }
            _ => 0,
        }
    }

    fn property_symbol_from_binding_element(&mut self, element: Node) -> SymbolId {
        let pattern = self.parent(element);
        let t = self.get_type_of_node(pattern);
        let name = self.name(element);
        let text = self.text_u16(name).to_vec();
        let atom = self.atoms.intern(&text);
        self.get_property_of_type(t, atom)
    }

    fn from_root(
        &mut self,
        symbol: SymbolId,
        callback: &mut dyn FnMut(&mut Self, SymbolId, Option<SymbolId>, Option<SymbolId>) -> Option<SymbolId>,
    ) -> Option<SymbolId> {
        for root in self.root_symbols(symbol) {
            if let Some(result) = callback(self, symbol, Some(root), None) {
                return Some(result);
            }
            let parent = self.symbol(root).parent;
            if parent != 0 && self.symbol(parent).flags & (sf::CLASS | sf::INTERFACE) != 0 {
                let name = self.symbol(root).name;
                let mut seen = HashSet::default();
                if let Some(result) = self.from_base_types(parent, name, symbol, root, &mut seen, callback) {
                    return Some(result);
                }
            }
        }
        None
    }

    fn from_base_types(
        &mut self,
        class: SymbolId,
        name: ferroedit_ts_syntax::ast::Atom,
        symbol: SymbolId,
        root: SymbolId,
        seen: &mut HashSet<SymbolId>,
        callback: &mut dyn FnMut(&mut Self, SymbolId, Option<SymbolId>, Option<SymbolId>) -> Option<SymbolId>,
    ) -> Option<SymbolId> {
        if self.symbol(class).flags & (sf::CLASS | sf::INTERFACE) == 0 || !seen.insert(class) {
            return None;
        }
        for declaration in self.symbol(class).declarations.clone() {
            for type_reference in self.all_super_type_nodes(declaration) {
                let t = self.get_type_of_node(type_reference);
                let type_symbol = self.ty(t).symbol;
                if type_symbol == 0 {
                    continue;
                }
                let property = self.get_property_of_type(t, name);
                if property != 0 {
                    for base in self.root_symbols(property) {
                        if let Some(result) = callback(self, symbol, Some(root), Some(base)) {
                            return Some(result);
                        }
                    }
                }
                if let Some(result) = self.from_base_types(type_symbol, name, symbol, root, seen, callback) {
                    return Some(result);
                }
            }
        }
        None
    }

    /// `getTypeOfAssignmentPattern`
    fn type_of_assignment_pattern(&mut self, expression: Node) -> Option<TypeId> {
        let parent = self.parent(expression);
        if self.kind(parent) == k::FOR_OF_STATEMENT {
            let iterated = self.check_right_hand_side_of_for_of(parent);
            return Some(self.check_destructuring_assignment(expression, iterated, 0));
        }
        if self.kind(parent) == k::BINARY_EXPRESSION {
            let right = self.child(parent, F::Right);
            let t = self.get_type_of_expression(right);
            return Some(self.check_destructuring_assignment(expression, t, 0));
        }
        if self.kind(parent) == k::PROPERTY_ASSIGNMENT {
            let object = self.parent(parent);
            let source = self.type_of_assignment_pattern(object).unwrap_or(self.intrinsics.error);
            let name = self.name(parent);
            let name_type = self.get_literal_type_from_property_name(name);
            let flags = super::index_types::access::EXPRESSION_POSITION
                | if self.has_default_value(parent) { super::index_types::access::ALLOW_MISSING } else { 0 };
            let element = self.get_indexed_access_type_at(source, name_type, flags, name).unwrap_or(self.intrinsics.unknown);
            let t = self.get_flow_type_of_destructuring(parent, element);
            let target = self.initializer(parent);
            return Some(self.check_destructuring_assignment(target, t, 0));
        }
        if self.kind(parent) != k::ARRAY_LITERAL_EXPRESSION {
            return None;
        }
        let source = self.type_of_assignment_pattern(parent).unwrap_or(self.intrinsics.error);
        let undefined = self.intrinsics.undefined;
        let element_type = self.check_iterated_type_or_element_type(
            super::iteration::iteration_use::ALLOWS_SYNC_ITERABLES | super::iteration::iteration_use::DESTRUCTURING,
            source,
            undefined,
            parent,
        );
        let index = self.elements(parent, F::Elements).iter().position(|&e| e == expression)?;
        let mut t = element_type;
        if self.is_array_like_type(source) {
            let index_type = self.get_number_literal_type(index as f64);
            let has_default = self.has_default_value(expression);
            let flags = super::index_types::access::EXPRESSION_POSITION
                | if has_default { super::index_types::access::ALLOW_MISSING } else { 0 };
            let accessed =
                self.get_indexed_access_type_at(source, index_type, flags, expression).unwrap_or(self.intrinsics.error);
            let assigned = if has_default {
                self.get_type_with_facts(accessed, crate::generated::flags::type_facts::NE_UNDEFINED)
            } else {
                accessed
            };
            t = self.get_flow_type_of_destructuring(expression, assigned);
        }
        Some(self.check_destructuring_assignment(expression, t, 0))
    }

    // ---- constructors ---------------------------------------------------------------------------

    fn constructor_references(&mut self, l: Loc, search: &Search, state: &mut State) {
        if l.keyword.is_none() && self.is_new_expression_target(l.node) {
            self.add_reference(l, search.symbol, state);
        }
        let parent = self.parent_of_loc(l);
        let file = l.node.file;
        // A group takes its place when it is asked for, whether or not anything is put in it
        // (`referenceAdder`).
        if matches!(self.kind(parent), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
            self.adder(search.symbol, state);
            self.own_constructor_references(search.symbol, file, search.symbol, state);
        } else if let Some(class) = self.class_extending(l) {
            self.adder(search.symbol, state);
            self.super_constructor_accesses(class, search.symbol, state);
            self.inherited_constructor_references(class, state);
        }
    }

    fn is_new_expression_target(&self, node: Node) -> bool {
        let mut target = node;
        let parent = self.parent(target);
        if parent.is_some() && self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && self.name(parent) == target {
            target = parent;
        }
        let call = self.parent(target);
        call.is_some() && self.kind(call) == k::NEW_EXPRESSION && self.expression(call) == target
    }

    fn class_extending(&mut self, l: Loc) -> Option<Node> {
        if l.keyword.is_some() {
            return None;
        }
        let mut target = l.node;
        let parent = self.parent(target);
        if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && self.name(parent) == target {
            target = parent;
        }
        let reference = self.parent(target);
        if self.kind(reference) != k::EXPRESSION_WITH_TYPE_ARGUMENTS {
            return None;
        }
        let clause = self.parent(reference);
        if self.kind(clause) != k::HERITAGE_CLAUSE || self.tree(clause).node(clause.id).aux != u32::from(k::EXTENDS_KEYWORD) {
            return None;
        }
        let class = self.parent(clause);
        matches!(self.kind(class), k::CLASS_DECLARATION | k::CLASS_EXPRESSION).then_some(class)
    }

    fn constructor_symbol(&mut self, class: SymbolId) -> SymbolId {
        let members = self.symbol(class).members;
        let name = self.atom("__constructor");
        self.table_get(members, name)
    }

    fn constructor_keyword(&self, constructor: Node) -> Loc {
        let modifiers = self.elements(constructor, F::Modifiers);
        let from = modifiers.last().map_or(self.pos(constructor), |&m| self.end(m));
        self.loc_of_token(constructor, k::CONSTRUCTOR_KEYWORD, from)
    }

    fn own_constructor_references(&mut self, class: SymbolId, file: u32, into: SymbolId, state: &mut State) {
        let constructor = self.constructor_symbol(class);
        if constructor != 0 {
            for declaration in self.symbol(constructor).declarations.clone() {
                let keyword = self.constructor_keyword(declaration);
                let entry = self.entry_of(keyword);
                self.add_entry(into, entry, state);
            }
        }
        let exports = self.symbol(class).exports;
        if exports != 0 {
            for member in self.table_symbols(exports) {
                let declaration = self.symbol(member).value_declaration;
                if declaration.is_some() && self.kind(declaration) == k::METHOD_DECLARATION {
                    let body = self.body(declaration);
                    if body.is_some() {
                        for this in self.descendants_of_kind(body, k::THIS_KEYWORD) {
                            if self.is_new_expression_target(this) {
                                let entry = self.node_entry(this);
                                self.add_entry(into, entry, state);
                            }
                        }
                    }
                }
            }
        }
        let _ = file;
    }

    fn descendants_of_kind(&self, node: Node, kind: u16) -> Vec<Node> {
        let mut found = Vec::new();
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        for child in children {
            let child = self.at(node, child);
            if self.kind(child) == kind {
                found.push(child);
            }
            found.extend(self.descendants_of_kind(child, kind));
        }
        found
    }

    fn super_constructor_accesses(&mut self, class: Node, into: SymbolId, state: &mut State) {
        let symbol = self.node_symbol(class);
        let constructor = self.constructor_symbol(symbol);
        if constructor == 0 {
            return;
        }
        for declaration in self.symbol(constructor).declarations.clone() {
            let body = self.body(declaration);
            if body.is_some() {
                for node in self.descendants_of_kind(body, k::SUPER_KEYWORD) {
                    let call = self.parent(node);
                    if self.kind(call) == k::CALL_EXPRESSION && self.expression(call) == node {
                        let entry = self.node_entry(node);
                        self.add_entry(into, entry, state);
                    }
                }
            }
        }
    }

    fn inherited_constructor_references(&mut self, class: Node, state: &mut State) {
        let symbol = self.node_symbol(class);
        if self.constructor_symbol(symbol) != 0 {
            return;
        }
        let search = self.create_search(symbol, None, None, vec![symbol]);
        self.references_in_container_or_files(symbol, state, &search);
    }

    fn class_static_this_references(&mut self, l: Loc, search: &Search, state: &mut State) {
        self.add_reference(l, search.symbol, state);
        let class = self.parent_of_loc(l);
        if state.use_ == Use::Rename || !matches!(self.kind(class), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
            return;
        }
        for member in self.elements(class, F::Members) {
            if !matches!(self.kind(member), k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
                || !u::is_static(self.tree(member), member.id)
            {
                continue;
            }
            let body = self.body(member);
            if body.is_some() {
                self.this_of_body(body, search.symbol, state);
            }
        }
    }

    fn this_of_body(&mut self, node: Node, into: SymbolId, state: &mut State) {
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        for child in children {
            let child = self.at(node, child);
            if self.kind(child) == k::THIS_KEYWORD {
                let entry = self.node_entry(child);
                self.add_entry(into, entry, state);
            } else if !u::is_function_like(self.tree(child), child.id) && !u::is_class_like(self.tree(child), child.id) {
                self.this_of_body(child, into, state);
            }
        }
    }

    // ---- imports and exports -------------------------------------------------------------------

    /// The import-like declarations of a file, each with its module specifier.
    fn imports_of_file(&mut self, file: usize) -> Vec<(Node, Node)> {
        let imports = self.program.files[file].imports.clone();
        imports
            .into_iter()
            .map(|id| {
                let specifier = Node { file: file as u32, id };
                let mut declaration = self.parent(specifier);
                if matches!(self.kind(declaration), k::EXTERNAL_MODULE_REFERENCE | k::LITERAL_TYPE) {
                    declaration = self.parent(declaration);
                }
                (declaration, specifier)
            })
            .collect()
    }

    fn direct_imports(&mut self, module: SymbolId, state: &mut State) -> Vec<Node> {
        if state.direct_imports.is_none() {
            let mut map: HashMap<SymbolId, Vec<Node>> = HashMap::default();
            for file in state.files.clone() {
                for (declaration, specifier) in self.imports_of_file(file) {
                    let symbol = self.get_symbol_at_location(specifier);
                    if symbol != 0 {
                        map.entry(symbol).or_default().push(declaration);
                    }
                }
            }
            state.direct_imports = Some(map);
        }
        state.direct_imports.as_ref().and_then(|m| m.get(&module)).cloned().unwrap_or_default()
    }

    /// The source file or ambient module an import declaration is written in.
    fn file_like_of_import(&mut self, node: Node) -> Node {
        if matches!(self.kind(node), k::CALL_EXPRESSION | k::JS_DOC_IMPORT_TAG) {
            return self.root_of(node.file as usize);
        }
        let parent = self.parent(node);
        if self.kind(parent) == k::SOURCE_FILE {
            parent
        } else {
            self.parent(parent)
        }
    }

    /// `getImportersForExport`
    fn importers_for_export(&mut self, info: ExportInfo, state: &mut State) -> (Vec<Node>, Vec<usize>) {
        let global = self.symbol(info.module).global_exports != 0;
        let mut direct = Vec::new();
        let mut indirect: Vec<Node> = Vec::new();
        let mut seen_direct = HashSet::default();
        self.handle_direct_imports(info.module, info, global, state, &mut seen_direct, &mut direct, &mut indirect);
        let users = if global {
            state.files.clone()
        } else {
            for declaration in self.symbol(info.module).declarations.clone() {
                if self.is_external_module_augmentation(declaration) && state.files.contains(&(declaration.file as usize)) {
                    self.add_indirect_user(declaration, false, state, &mut indirect);
                }
            }
            indirect.iter().map(|n| n.file as usize).collect()
        };
        (direct, users)
    }

    fn add_indirect_user(&mut self, file_like: Node, transitive: bool, state: &mut State, indirect: &mut Vec<Node>) {
        if indirect.contains(&file_like) {
            return;
        }
        indirect.push(file_like);
        if !transitive {
            return;
        }
        let symbol = self.node_symbol(file_like);
        let symbol = self.get_merged_symbol(symbol);
        if symbol == 0 {
            return;
        }
        for import in self.direct_imports(symbol, state) {
            if self.kind(import) != k::IMPORT_TYPE {
                let user = self.file_like_of_import(import);
                self.add_indirect_user(user, true, state, indirect);
            }
        }
    }

    fn is_exported_ancestor(&mut self, node: Node, stop_at_ambient_module: bool) -> bool {
        let mut current = node;
        while current.is_some() {
            if stop_at_ambient_module && self.kind(current) == k::MODULE_DECLARATION && self.is_ambient_module(current) {
                return false;
            }
            if u::has_syntactic_modifier(self.tree(current), current.id, mf::EXPORT) {
                return true;
            }
            current = self.parent(current);
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_direct_imports(
        &mut self,
        module: SymbolId,
        info: ExportInfo,
        global: bool,
        state: &mut State,
        seen: &mut HashSet<Node>,
        direct: &mut Vec<Node>,
        indirect: &mut Vec<Node>,
    ) {
        for import in self.direct_imports(module, state) {
            if !seen.insert(import) {
                continue;
            }
            match self.kind(import) {
                k::CALL_EXPRESSION => {
                    if self.is_import_call(import) {
                        let mut top = import;
                        while top.is_some() && !(self.kind(top) == k::MODULE_DECLARATION && self.is_ambient_module(top)) {
                            top = self.parent(top);
                        }
                        let top = if top.is_some() { top } else { self.root_of(import.file as usize) };
                        let exported = self.is_exported_ancestor(import, true);
                        self.add_indirect_user(top, exported, state, indirect);
                    } else if !global {
                        let parent = self.parent(import);
                        if info.kind == ExportKind::ExportEquals && self.kind(parent) == k::VARIABLE_DECLARATION {
                            let name = self.name(parent);
                            if self.kind(name) == k::IDENTIFIER {
                                direct.push(name);
                            }
                        }
                    }
                }
                k::IMPORT_EQUALS_DECLARATION => {
                    let name = self.name(import);
                    let re_export = u::has_syntactic_modifier(self.tree(import), import.id, mf::EXPORT);
                    self.handle_namespace_import(import, name, re_export, false, info, global, state, direct, indirect);
                }
                k::IMPORT_DECLARATION | k::JS_DOC_IMPORT_TAG => {
                    direct.push(import);
                    let clause = self.child(import, F::ImportClause);
                    let bindings = if clause.is_some() { self.child(clause, F::NamedBindings) } else { Node::NONE };
                    if bindings.is_some() && self.kind(bindings) == k::NAMESPACE_IMPORT {
                        let name = self.name(bindings);
                        self.handle_namespace_import(import, name, false, true, info, global, state, direct, indirect);
                    } else if !global && clause.is_some() && self.name(clause).is_some() {
                        let user = self.file_like_of_import(import);
                        self.add_indirect_user(user, false, state, indirect);
                    }
                }
                k::EXPORT_DECLARATION => {
                    let clause = self.child(import, F::ExportClause);
                    if clause.is_none() {
                        let file_like = self.file_like_of_import(import);
                        let containing = self.node_symbol(file_like);
                        let containing = self.get_merged_symbol(containing);
                        self.handle_direct_imports(containing, info, global, state, seen, direct, indirect);
                    } else if self.kind(clause) == k::NAMESPACE_EXPORT {
                        let user = self.file_like_of_import(import);
                        self.add_indirect_user(user, true, state, indirect);
                    } else {
                        direct.push(import);
                    }
                }
                k::IMPORT_TYPE => {
                    let is_type_of = self.tree(import).node(import.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_OF != 0;
                    if !global && is_type_of && self.child(import, F::Qualifier).is_none() && self.is_exported_ancestor(import, false) {
                        let root = self.root_of(import.file as usize);
                        self.add_indirect_user(root, true, state, indirect);
                    }
                    direct.push(import);
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_namespace_import(
        &mut self,
        declaration: Node,
        name: Node,
        re_export: bool,
        already_added: bool,
        info: ExportInfo,
        global: bool,
        state: &mut State,
        direct: &mut Vec<Node>,
        indirect: &mut Vec<Node>,
    ) {
        if info.kind == ExportKind::ExportEquals {
            if !already_added {
                direct.push(declaration);
            }
        } else if !global {
            let file_like = self.file_like_of_import(declaration);
            let transitive = re_export || self.has_namespace_re_export(file_like, name);
            self.add_indirect_user(file_like, transitive, state, indirect);
        }
    }

    fn has_namespace_re_export(&mut self, file_like: Node, name: Node) -> bool {
        let namespace = self.get_symbol_at_location(name);
        let statements = if self.kind(file_like) == k::SOURCE_FILE {
            self.elements(file_like, F::Statements)
        } else {
            let body = self.body(file_like);
            self.elements(body, F::Statements)
        };
        for statement in statements {
            if self.kind(statement) != k::EXPORT_DECLARATION || self.child(statement, F::ModuleSpecifier).is_some() {
                continue;
            }
            let clause = self.child(statement, F::ExportClause);
            if clause.is_some() && self.kind(clause) == k::NAMED_EXPORTS {
                for element in self.elements(clause, F::Elements) {
                    if self.export_specifier_local_target(element) == namespace {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// `getSearchesFromDirectImports`
    fn searches_from_direct_imports(&mut self, direct: &[Node], export: SymbolId, kind: ExportKind, rename: bool) -> (Vec<(Node, SymbolId)>, Vec<Node>) {
        let mut searches = Vec::new();
        let mut singles = Vec::new();
        let export_name = self.symbol(export).name;
        let export_text = self.atoms.get(export_name).to_vec();
        let matches = |name: &[u16]| name == export_text.as_slice() || kind != ExportKind::Named && name == utf16("default").as_slice();
        for &declaration in direct {
            match self.kind(declaration) {
                k::IMPORT_EQUALS_DECLARATION => {
                    let reference = self.child(declaration, F::ModuleReference);
                    if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                        let name = self.name(declaration);
                        let text = self.text_u16(name).to_vec();
                        if kind == ExportKind::ExportEquals && (!rename || matches(&text)) {
                            let symbol = self.get_symbol_at_location(name);
                            searches.push((name, symbol));
                        }
                    }
                }
                k::IDENTIFIER => {
                    let text = self.text_u16(declaration).to_vec();
                    if kind == ExportKind::ExportEquals && (!rename || matches(&text)) {
                        let symbol = self.get_symbol_at_location(declaration);
                        searches.push((declaration, symbol));
                    }
                }
                k::IMPORT_TYPE => {
                    let qualifier = self.child(declaration, F::Qualifier);
                    if qualifier.is_some() {
                        let first = self.get_first_identifier(qualifier);
                        if self.written_text(first) == self.symbol_name(export).as_slice() {
                            singles.push(first);
                        }
                    } else if kind == ExportKind::ExportEquals {
                        let argument = self.child(declaration, F::Argument);
                        singles.push(self.child(argument, F::Literal));
                    }
                }
                k::EXPORT_DECLARATION | k::IMPORT_DECLARATION | k::JS_DOC_IMPORT_TAG => {
                    let specifier = self.child(declaration, F::ModuleSpecifier);
                    if self.kind(specifier) != k::STRING_LITERAL {
                        continue;
                    }
                    let mut named = Node::NONE;
                    let mut default_name = Node::NONE;
                    if self.kind(declaration) == k::EXPORT_DECLARATION {
                        let clause = self.child(declaration, F::ExportClause);
                        if clause.is_some() && self.kind(clause) == k::NAMED_EXPORTS {
                            named = clause;
                        }
                    } else {
                        let clause = self.child(declaration, F::ImportClause);
                        if clause.is_some() {
                            default_name = self.name(clause);
                            let bindings = self.child(clause, F::NamedBindings);
                            if bindings.is_some() && self.kind(bindings) == k::NAMESPACE_IMPORT {
                                let name = self.name(bindings);
                                let text = self.text_u16(name).to_vec();
                                if kind == ExportKind::ExportEquals && (!rename || matches(&text)) {
                                    let symbol = self.get_symbol_at_location(name);
                                    searches.push((name, symbol));
                                }
                            } else if bindings.is_some() && kind != ExportKind::ExportEquals {
                                named = bindings;
                            }
                        }
                    }
                    if named.is_some() {
                        for element in self.elements(named, F::Elements) {
                            let name = self.name(element);
                            let property = self.child(element, F::PropertyName);
                            let written = if property.is_some() { property } else { name };
                            if !matches(self.text_u16(written)) {
                                continue;
                            }
                            if property.is_some() {
                                singles.push(property);
                                if !rename || self.text_u16(name) == export_text.as_slice() {
                                    let symbol = self.get_symbol_at_location(name);
                                    searches.push((name, symbol));
                                }
                            } else {
                                let symbol = self.get_symbol_at_location(name);
                                searches.push((name, symbol));
                            }
                        }
                    }
                    if default_name.is_some() && kind != ExportKind::Named {
                        let escaped_no_default = self.name_no_default(export);
                        if !rename || Some(self.text_u16(default_name).to_vec()) == escaped_no_default {
                            let symbol = self.get_symbol_at_location(default_name);
                            searches.push((default_name, symbol));
                        }
                    }
                }
                _ => {}
            }
        }
        (searches, singles)
    }

    /// `symbolEscapedNameNoDefault`
    fn name_no_default(&mut self, symbol: SymbolId) -> Option<Vec<u16>> {
        let name = self.atoms.get(self.symbol(symbol).name).to_vec();
        if name != utf16("default") {
            return Some(name);
        }
        for declaration in self.symbol(symbol).declarations.clone() {
            let written = self.name_of_declaration(declaration);
            if written.is_some() && self.kind(written) == k::IDENTIFIER {
                return Some(self.text_u16(written).to_vec());
            }
        }
        None
    }

    fn search_for_imports_of_export(&mut self, location: Loc, export: SymbolId, info: ExportInfo, state: &mut State) {
        let (direct, users) = self.importers_for_export(info, state);
        let (searches, singles) = self.searches_from_direct_imports(&direct, export, info.kind, state.use_ == Use::Rename);
        if !singles.is_empty() {
            self.adder(export, state);
            for single in singles {
                let loc = self.loc_of_node(single);
                if self.meaning_of_loc(loc) & state.meaning == 0 {
                    continue;
                }
                if state.use_ == Use::Rename {
                    let parent = self.parent(single);
                    let specifier = matches!(self.kind(parent), k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER);
                    if self.kind(single) != k::IDENTIFIER && !specifier {
                        continue;
                    }
                    if specifier && self.text_u16(single) == utf16("default").as_slice() {
                        continue;
                    }
                }
                let entry = self.node_entry(single);
                self.add_entry(export, entry, state);
            }
        }
        for (import_location, import_symbol) in searches {
            let search = self.create_search(import_symbol, Some(ImportExport::Export), None, vec![import_symbol]);
            let root = self.root_of(import_location.file as usize);
            self.references_in_container(root, &search, state, true);
        }
        if !users.is_empty() {
            let indirect = match info.kind {
                ExportKind::Named => Some(self.create_search(export, Some(ImportExport::Export), None, vec![export])),
                ExportKind::Default if state.use_ != Use::Rename => {
                    Some(self.create_search(export, Some(ImportExport::Export), Some(utf16("default")), vec![export]))
                }
                _ => None,
            };
            if let Some(search) = indirect {
                for user in users {
                    let root = self.root_of(user);
                    self.references_in_container(root, &search, state, true);
                }
            }
        }
        let _ = location;
    }

    fn search_for_imported_symbol(&mut self, symbol: SymbolId, state: &mut State) {
        for declaration in self.symbol(symbol).declarations.clone() {
            let file = declaration.file as usize;
            let search = self.create_search(symbol, Some(ImportExport::Import), None, vec![symbol]);
            let add = state.files.contains(&file);
            let root = self.root_of(file);
            self.references_in_container(root, &search, state, add);
        }
    }

    fn export_info(&mut self, symbol: SymbolId, kind: ExportKind) -> Option<ExportInfo> {
        let parent = self.symbol(symbol).parent;
        if parent == 0 {
            return None;
        }
        let module = self.get_merged_symbol(parent);
        self.is_external_module_symbol(module).then_some(ExportInfo { module, kind })
    }

    fn import_or_export_references(&mut self, l: Loc, symbol: SymbolId, search: &Search, state: &mut State) {
        let coming_from_export = search.coming_from == Some(ImportExport::Export);
        match self.export_of_location(l, symbol, coming_from_export) {
            Some(Exported::Export(symbol, info)) => self.search_for_imports_of_export(l, symbol, info, state),
            Some(Exported::Import(symbol)) => self.search_for_imported_symbol(symbol, state),
            None => {
                if !coming_from_export {
                    if let Some(imported) = self.import_of_location(l, symbol) {
                        self.search_for_imported_symbol(imported, state);
                    }
                }
            }
        }
    }

    /// The `getExport` half of `getImportOrExportSymbol`.
    fn export_of_location(&mut self, l: Loc, symbol: SymbolId, coming_from_export: bool) -> Option<Exported> {
        let node = l.node;
        let parent = self.parent_of_loc(l);
        if parent.is_none() {
            return None;
        }
        let grand_parent = self.parent(parent);
        let default_kind = |c: &Self, n: Node| {
            if u::has_syntactic_modifier(c.tree(n), n.id, mf::DEFAULT) {
                ExportKind::Default
            } else {
                ExportKind::Named
            }
        };
        if self.symbol(symbol).export_symbol != 0 {
            if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
                if self.symbol(symbol).declarations.iter().any(|&d| d == parent) && self.kind(grand_parent) == k::BINARY_EXPRESSION {
                    return self.special_property_export(grand_parent, symbol, false);
                }
                return None;
            }
            let export = self.symbol(symbol).export_symbol;
            let kind = default_kind(self, parent);
            return self.export_info(export, kind).map(|info| Exported::Export(export, info));
        }
        let export_node = self.export_node(parent, node);
        if export_node.is_some() && u::has_syntactic_modifier(self.tree(export_node), export_node.id, mf::EXPORT) {
            if self.kind(export_node) == k::IMPORT_EQUALS_DECLARATION && self.child(export_node, F::ModuleReference) == node {
                if coming_from_export {
                    return None;
                }
                let name = self.name(export_node);
                let local = self.get_symbol_at_location(name);
                return Some(Exported::Import(local));
            }
            let kind = default_kind(self, export_node);
            return self.export_info(symbol, kind).map(|info| Exported::Export(symbol, info));
        }
        match self.kind(parent) {
            k::NAMESPACE_EXPORT => return self.export_info(symbol, ExportKind::Named).map(|info| Exported::Export(symbol, info)),
            k::EXPORT_ASSIGNMENT => return self.export_assignment_export(parent, symbol),
            _ => {}
        }
        if grand_parent.is_some() && self.kind(grand_parent) == k::EXPORT_ASSIGNMENT {
            return self.export_assignment_export(grand_parent, symbol);
        }
        if self.kind(parent) == k::BINARY_EXPRESSION {
            return self.special_property_export(parent, symbol, true);
        }
        if grand_parent.is_some() && self.kind(grand_parent) == k::BINARY_EXPRESSION {
            return self.special_property_export(grand_parent, symbol, true);
        }
        if matches!(self.kind(parent), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG) {
            return self.export_info(symbol, ExportKind::Named).map(|info| Exported::Export(symbol, info));
        }
        None
    }

    fn export_assignment_export(&mut self, assignment: Node, symbol: SymbolId) -> Option<Exported> {
        let declared = self.node_symbol(assignment);
        let module = self.symbol(declared).parent;
        if module == 0 {
            return None;
        }
        let is_export_equals = self.tree(assignment).node(assignment.id).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0;
        let kind = if is_export_equals { ExportKind::ExportEquals } else { ExportKind::Default };
        Some(Exported::Export(symbol, ExportInfo { module, kind }))
    }

    fn special_property_export(&mut self, node: Node, symbol: SymbolId, use_left: bool) -> Option<Exported> {
        let kind = match u::assignment_declaration_kind(self.tree(node), node.id) {
            1 => ExportKind::Named,
            2 => ExportKind::ExportEquals,
            _ => return None,
        };
        let symbol = if use_left {
            let left = self.child(node, F::Left);
            let name = if self.kind(left) == k::PROPERTY_ACCESS_EXPRESSION {
                self.name(left)
            } else {
                self.child(left, F::ArgumentExpression)
            };
            self.get_symbol_at_location(name)
        } else {
            symbol
        };
        if symbol == 0 {
            return None;
        }
        self.export_info(symbol, kind).map(|info| Exported::Export(symbol, info))
    }

    fn export_node(&mut self, parent: Node, node: Node) -> Node {
        let declaration = match self.kind(parent) {
            k::VARIABLE_DECLARATION => parent,
            k::BINDING_ELEMENT => {
                let mut current = self.parent(parent);
                while self.kind(self.parent(current)) == k::BINDING_ELEMENT {
                    current = self.parent(self.parent(current));
                }
                self.parent(current)
            }
            _ => return parent,
        };
        if self.name(parent) != node {
            return Node::NONE;
        }
        let list = self.parent(declaration);
        if self.kind(list) == k::CATCH_CLAUSE {
            return Node::NONE;
        }
        let statement = self.parent(list);
        if self.kind(statement) == k::VARIABLE_STATEMENT {
            statement
        } else {
            Node::NONE
        }
    }

    /// The `getImport` half of `getImportOrExportSymbol`.
    fn import_of_location(&mut self, l: Loc, symbol: SymbolId) -> Option<SymbolId> {
        if l.keyword.is_some() {
            return None;
        }
        let node = l.node;
        let parent = self.parent(node);
        let is_import = match self.kind(parent) {
            k::IMPORT_EQUALS_DECLARATION => {
                let reference = self.child(parent, F::ModuleReference);
                self.name(parent) == node && self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE
            }
            k::IMPORT_SPECIFIER => self.child(parent, F::PropertyName).is_none(),
            k::IMPORT_CLAUSE | k::NAMESPACE_IMPORT => true,
            // A name taken from `require` in JavaScript.
            k::BINDING_ELEMENT if self.is_in_js_file(node) => {
                let declaration = self.parent(self.parent(parent));
                if self.kind(declaration) == k::VARIABLE_DECLARATION {
                    let mut value = self.child(declaration, F::Initializer);
                    while value.is_some() && matches!(self.kind(value), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
                        value = self.expression(value);
                    }
                    value.is_some() && self.kind(value) == k::CALL_EXPRESSION && self.is_require_call(value, true)
                } else {
                    false
                }
            }
            _ => false,
        };
        if !is_import {
            return None;
        }
        let mut imported = self.get_immediate_aliased_symbol(symbol);
        if imported == 0 {
            return None;
        }
        imported = self.skip_export_specifier_symbol(imported);
        if self.atoms.get(self.symbol(imported).name) == utf16("export=").as_slice() {
            imported = self.export_equals_local_symbol(imported);
            if imported == 0 {
                return None;
            }
        }
        let name = self.name_no_default(imported);
        let own = self.atoms.get(self.symbol(symbol).name).to_vec();
        match name {
            None => Some(imported),
            Some(name) if name == utf16("default") || name == own => Some(imported),
            _ => None,
        }
    }

    fn skip_export_specifier_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) == k::PROPERTY_ACCESS_EXPRESSION
                && u::is_module_exports_access_expression(self.tree(declaration), self.expression(declaration).id)
                && self.kind(self.name(declaration)) != k::PRIVATE_IDENTIFIER
            {
                return self.get_symbol_at_location(declaration);
            }
            // `module.exports = { a }` exports the local itself.
            if self.kind(declaration) == k::SHORTHAND_PROPERTY_ASSIGNMENT {
                let above = self.parent(self.parent(declaration));
                if self.kind(above) == k::BINARY_EXPRESSION && u::assignment_declaration_kind(self.tree(above), above.id) == u::assignment::MODULE_EXPORTS {
                    let name = self.name(declaration);
                    let text = self.text(name);
                    return self.resolve_name(name, text, sf::VALUE | sf::TYPE | sf::NAMESPACE | sf::ALIAS, None, false, false);
                }
            }
            if self.kind(declaration) == k::EXPORT_SPECIFIER && self.child(declaration, F::PropertyName).is_none() {
                let export = self.parent(self.parent(declaration));
                if self.child(export, F::ModuleSpecifier).is_none() {
                    let target = self.export_specifier_local_target(declaration);
                    return if target != 0 { target } else { symbol };
                }
            }
        }
        symbol
    }

    fn export_equals_local_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        if self.symbol(symbol).flags & sf::ALIAS != 0 {
            return self.get_immediate_aliased_symbol(symbol);
        }
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() {
            return 0;
        }
        match self.kind(declaration) {
            k::EXPORT_ASSIGNMENT => {
                let expression = self.expression(declaration);
                self.node_symbol(expression)
            }
            k::BINARY_EXPRESSION => {
                let right = self.child(declaration, F::Right);
                self.node_symbol(right)
            }
            k::SOURCE_FILE => self.node_symbol(declaration),
            _ => 0,
        }
    }

    // ---- string literals ------------------------------------------------------------------------

    /// `getReferencesForStringLiteral`
    fn string_literal_entries(&mut self, node: Node, files: &[usize]) -> Vec<Entry> {
        let wanted = self.contextual_type_from_parent_or_type_node(node);
        let text = self.text_u16(node).to_vec();
        let mut entries = Vec::new();
        for &file in files {
            let root = self.root_of(file);
            for location in self.word_locations(file, &text, root) {
                if location.keyword.is_some() {
                    continue;
                }
                let found = location.node;
                if !matches!(self.kind(found), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
                    || self.text_u16(found) != text.as_slice()
                {
                    continue;
                }
                match wanted {
                    Some(t) => {
                        let other = self.contextual_type_from_parent_or_type_node(found);
                        if t != self.intrinsics.string && (Some(t) == other || self.is_string_literal_property_reference(found)) {
                            entries.push(self.node_entry(found));
                        }
                    }
                    None => {
                        let multiline = self.kind(found) == k::NO_SUBSTITUTION_TEMPLATE_LITERAL
                            && self.program.files[file].text[location.start as usize..location.end as usize]
                                .iter()
                                .any(|&c| chars::is_line_break(i32::from(c)));
                        if !multiline {
                            entries.push(self.node_entry(found));
                        }
                    }
                }
            }
        }
        entries
    }

    fn contextual_type_from_parent_or_type_node(&mut self, node: Node) -> Option<TypeId> {
        if self.node_flags(node) & ferroedit_ts_syntax::ast::flags::JSDOC != 0 {
            return None;
        }
        if let Some(t) = self.contextual_type_from_parent(node, 0) {
            return Some(t);
        }
        let mut current = node;
        let mut last = Node::NONE;
        while current.is_some() {
            if is_type_node_kind(self.kind(current)) {
                last = current;
            }
            let parent = self.parent(current);
            let continues = parent.is_some()
                && (self.kind(parent) == k::QUALIFIED_NAME
                    || is_type_node_kind(self.kind(parent))
                    || is_type_element(self.kind(parent)));
            if !continues {
                break;
            }
            current = parent;
        }
        last.is_some().then(|| self.get_type_of_node(last))
    }

    fn is_string_literal_property_reference(&mut self, node: Node) -> bool {
        let parent = self.parent(node);
        if self.kind(parent) != k::PROPERTY_SIGNATURE {
            return false;
        }
        let container = self.parent(parent);
        let t = self.get_type_of_node(container);
        let text = self.text_u16(node).to_vec();
        let atom = self.atoms.intern(&text);
        self.get_property_of_type(t, atom) != 0
    }

    // ---- renaming -------------------------------------------------------------------------------

    fn is_eligible_for_rename(&mut self, l: Loc) -> bool {
        match self.kind_of_loc(l) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::THIS_KEYWORD => true,
            k::NUMERIC_LITERAL => self.is_literal_name_of_property_or_index(l.node),
            _ => false,
        }
    }

    /// `getRenameInfo`, never renaming the file a path names.
    pub fn rename_info(&mut self, file: usize, position: usize) -> RenameInfo {
        self.semantic_diagnostics(file);
        if let Some(location) = self.location_at(file, position) {
            let location = self.adjusted_location(location, true);
            if self.is_eligible_for_rename(location) {
                if let Some(info) = self.rename_info_of(location) {
                    return info;
                }
            }
        }
        rename_error(d::You_cannot_rename_this_element.text)
    }

    fn rename_info_of(&mut self, l: Loc) -> Option<RenameInfo> {
        let symbol = self.symbol_at_loc(l);
        let node = l.node;
        let string = l.keyword.is_none() && matches!(self.kind(node), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL);
        if symbol == 0 {
            if string {
                let t = self.contextual_type_from_parent_or_type_node(node)?;
                let strings = self.flags(t) & tf::STRING_LITERAL != 0
                    || self.flags(t) & tf::UNION != 0
                        && self.types_of(t).iter().all(|&m| self.flags(m) & tf::STRING_LITERAL != 0);
                if strings {
                    let text = self.text_u16(node).to_vec();
                    return Some(self.rename_success(l, text.clone(), text, "string", String::new()));
                }
            } else if self.is_label_name(l) {
                let text = self.written_text(node).to_vec();
                return Some(self.rename_success(l, text.clone(), text, "label", String::new()));
            }
            return None;
        }
        let declarations = self.symbol(symbol).declarations.to_vec();
        if declarations.is_empty() {
            return None;
        }
        let in_library = declarations.iter().any(|&d| {
            let source = &self.program.files[d.file as usize];
            source.is_default_lib && source.file_name.ends_with(".d.ts")
        });
        if in_library {
            return Some(rename_error(d::You_cannot_rename_elements_that_are_defined_in_the_standard_TypeScript_library.text));
        }
        let parent = self.symbol(symbol).parent;
        if l.keyword.is_none()
            && self.kind(node) == k::IDENTIFIER
            && self.text_u16(node) == utf16("default").as_slice()
            && parent != 0
            && self.symbol(parent).flags & sf::MODULE != 0
        {
            return None;
        }
        if string && self.program.files[node.file as usize].imports.contains(&node.id) {
            return None;
        }
        if let Some(message) = self.would_rename_in_other_node_modules(node.file as usize, symbol) {
            return Some(rename_error(message));
        }
        // `this` as a token, also where it is written as a type.
        self.at_this_token = l.keyword == Some(k::THIS_KEYWORD);
        let kind = self.symbol_kind(symbol, node);
        self.at_this_token = false;
        let parent_node = self.parent_of_loc(l);
        let specifier_name = l.keyword.is_none()
            && (matches!(self.kind(parent_node), k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER)
                && self.child(parent_node, F::PropertyName) == node
                || matches!(self.kind(node), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL)
                    && self.kind(parent_node) == k::COMPUTED_PROPERTY_NAME);
        let (display, full) = if specifier_name {
            let text = self.written_text(node).to_vec();
            (strip_quotes(&text), strip_quotes(&text))
        } else {
            let display = self.quoted_module_name(symbol).unwrap_or_else(|| self.symbol_name_as_written(symbol));
            (display, self.get_fully_qualified_name(symbol))
        };
        let modifiers = self.symbol_modifiers(symbol);
        Some(self.rename_success(l, display, full, kind, modifiers))
    }

    /// `wouldRenameInOtherNodeModules`: a package's own files may rename what the package declares.
    fn would_rename_in_other_node_modules(&mut self, original: usize, mut symbol: SymbolId) -> Option<&'static str> {
        if self.symbol(symbol).flags & sf::ALIAS != 0 {
            let specifier = self.symbol(symbol).declarations.iter().copied().find(|&d| self.kind(d) == k::IMPORT_SPECIFIER);
            if specifier.is_some_and(|d| self.child(d, F::PropertyName).is_none()) {
                symbol = self.resolve_alias(symbol);
            }
        }
        // The folders down to the package under the last `node_modules`.
        fn package(path: &str) -> Option<Vec<&str>> {
            let parts: Vec<&str> = path.split('/').collect();
            let at = parts.iter().rposition(|&part| part == "node_modules")?;
            Some(parts[..parts.len().min(at + 2)].to_vec())
        }
        let program = self.program;
        let declarations = self.symbol(symbol).declarations.clone();
        let mut declared = declarations.iter().filter_map(|d| package(&program.files[d.file as usize].file_name));
        match package(&program.files[original].file_name) {
            None => declared.next().map(|_| d::You_cannot_rename_elements_that_are_defined_in_a_node_modules_folder.text),
            Some(own) => declared
                .any(|other| other != own)
                .then_some(d::You_cannot_rename_elements_that_are_defined_in_another_node_modules_folder.text),
        }
    }

    fn is_label_name(&mut self, l: Loc) -> bool {
        if l.keyword.is_some() || self.kind(l.node) != k::IDENTIFIER {
            return false;
        }
        let parent = self.parent(l.node);
        matches!(self.kind(parent), k::LABELED_STATEMENT | k::BREAK_STATEMENT | k::CONTINUE_STATEMENT)
            && self.child(parent, F::Label) == l.node
    }

    fn rename_success(&mut self, l: Loc, display_name: Vec<u16>, full_display_name: Vec<u16>, kind: &'static str, kind_modifiers: String) -> RenameInfo {
        let (mut start, mut length) = (l.start, l.end - l.start);
        if l.keyword.is_none() && matches!(self.kind(l.node), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
            start += 1;
            length = length.saturating_sub(2);
        }
        RenameInfo {
            can_rename: true,
            error: "",
            kind,
            display_name,
            full_display_name,
            kind_modifiers,
            trigger_start: start,
            trigger_length: length,
        }
    }
}

enum Exported {
    Export(SymbolId, ExportInfo),
    Import(SymbolId),
}

fn is_type_element(kind: u16) -> bool {
    matches!(
        kind,
        k::PROPERTY_SIGNATURE
            | k::METHOD_SIGNATURE
            | k::CALL_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
    )
}

pub(crate) fn is_modifier_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::ABSTRACT_KEYWORD
            | k::ACCESSOR_KEYWORD
            | k::ASYNC_KEYWORD
            | k::CONST_KEYWORD
            | k::DECLARE_KEYWORD
            | k::DEFAULT_KEYWORD
            | k::EXPORT_KEYWORD
            | k::IN_KEYWORD
            | k::PUBLIC_KEYWORD
            | k::PRIVATE_KEYWORD
            | k::PROTECTED_KEYWORD
            | k::READONLY_KEYWORD
            | k::STATIC_KEYWORD
            | k::OUT_KEYWORD
            | k::OVERRIDE_KEYWORD
    )
}

fn rename_error(message: &'static str) -> RenameInfo {
    RenameInfo { can_rename: false, error: message, ..RenameInfo::default() }
}

fn strip_quotes(name: &[u16]) -> Vec<u16> {
    let quote = |c: u16| c == u16::from(b'\'') || c == u16::from(b'"') || c == u16::from(b'`');
    match name {
        [first, inner @ .., last] if first == last && quote(*first) => inner.to_vec(),
        _ => name.to_vec(),
    }
}
