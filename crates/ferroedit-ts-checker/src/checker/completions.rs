//! `getCompletionsAtPosition` and `getCompletionEntryDetails` as Monaco's worker calls them: with no
//! preferences, so nothing is imported for the user and no entry inserts anything but its name.

use std::cmp::Ordering;
use ferroedit_ts_syntax::hash::{HashMap, HashSet};

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_syntax::ast::{Atom, NodeId};
use ferroedit_ts_syntax::chars;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::scanner::{number_to_string, string_to_token, token_to_string};
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::quick_info::Tag;
use super::signature_help::{Finder, Invocation};
use super::Checker;
use crate::generated::flags::{symbol_flags as sf, type_flags as tf};

/// `ScriptElementKindModifier` and the rest of an entry that Monaco reads.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: Vec<u16>,
    pub kind: &'static str,
    pub kind_modifiers: String,
    pub sort_text: String,
    /// The start and length of what the entry replaces, when that is not the word at the position.
    pub replacement: Option<(u32, u32)>,
}

#[derive(Debug, Default)]
pub struct Details {
    pub name: Vec<u16>,
    pub kind: &'static str,
    pub kind_modifiers: String,
    pub display: Vec<u16>,
    pub documentation: Vec<u16>,
    pub tags: Vec<Tag>,
}

pub(crate) mod sort {
    pub const LOCAL_DECLARATION_PRIORITY: &str = "10";
    pub const LOCATION_PRIORITY: &str = "11";
    pub const OPTIONAL_MEMBER: &str = "12";
    pub const MEMBER_DECLARED_BY_SPREAD_ASSIGNMENT: &str = "13";
    pub const GLOBALS_OR_KEYWORDS: &str = "15";
    pub const JAVASCRIPT_IDENTIFIERS: &str = "18";
}

/// `CompletionKind`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    ObjectPropertyDeclaration,
    Global,
    PropertyAccess,
    MemberLike,
    String,
    None,
}

/// `KeywordCompletionFilters`
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keywords {
    None,
    All,
    ClassElement,
    InterfaceElement,
    ConstructorParameter,
    FunctionLikeBody,
    TypeAssertion,
    Type,
    TypeKeyword,
}

#[derive(Clone, PartialEq)]
pub(crate) enum Origin {
    /// The first symbol in a computed property name, offered for the property it names.
    SymbolMember,
    TypeOnlyAlias,
    /// A class member with a computed name, shown as written.
    Computed(Vec<u16>),
    Ignore,
}

#[derive(Clone)]
pub(crate) enum Literal {
    String(Vec<u16>),
    Number(f64),
    BigInt(bool, Vec<u16>),
}

struct SymbolData {
    symbols: Vec<SymbolId>,
    origins: HashMap<usize, Origin>,
    sort: HashMap<SymbolId, &'static str>,
    kind: Kind,
    new_identifier: bool,
    location: NodeId,
    keywords: Keywords,
    literals: Vec<Literal>,
    context_token: Option<NodeId>,
    property_access: Option<NodeId>,
    jsx_initializer: bool,
    jsdoc_type: bool,
    type_only: bool,
    jsx_identifier: bool,
}

enum Data {
    Symbols(Box<SymbolData>),
    JsDocTagName,
    JsDocTag,
    JsDocParameterName(Node),
    Keywords(Vec<u16>),
}

const JSDOC_TAG_NAMES: [&str; 84] = [
    "abstract", "access", "alias", "argument", "async", "augments", "author", "borrows", "callback", "class",
    "classdesc", "constant", "constructor", "constructs", "copyright", "default", "deprecated", "description",
    "emits", "enum", "event", "example", "exports", "extends", "external", "field", "file", "fileoverview",
    "fires", "function", "generator", "global", "hideconstructor", "host", "ignore", "implements", "import",
    "inheritdoc", "inner", "instance", "interface", "kind", "lends", "license", "link", "linkcode",
    "linkplain", "listens", "member", "memberof", "method", "mixes", "module", "name", "namespace", "overload",
    "override", "package", "param", "private", "prop", "property", "protected", "public", "readonly",
    "requires", "returns", "satisfies", "see", "since", "static", "summary", "template", "this", "throws",
    "todo", "tutorial", "type", "typedef", "var", "variation", "version", "virtual", "yields",
];

const NODE_FLAGS_AMBIENT: u32 = 1 << 25;

// ---- keywords ------------------------------------------------------------------------------------

fn is_contextual_keyword(kind: u16) -> bool {
    (k::ABSTRACT_KEYWORD..=k::DEFER_KEYWORD).contains(&kind)
}

pub(crate) fn is_type_keyword(kind: u16) -> bool {
    matches!(
        kind,
        k::ANY_KEYWORD
            | k::ASSERTS_KEYWORD
            | k::BIG_INT_KEYWORD
            | k::BOOLEAN_KEYWORD
            | k::FALSE_KEYWORD
            | k::INFER_KEYWORD
            | k::KEY_OF_KEYWORD
            | k::NEVER_KEYWORD
            | k::NULL_KEYWORD
            | k::NUMBER_KEYWORD
            | k::OBJECT_KEYWORD
            | k::READONLY_KEYWORD
            | k::STRING_KEYWORD
            | k::SYMBOL_KEYWORD
            | k::TYPE_OF_KEYWORD
            | k::TRUE_KEYWORD
            | k::VOID_KEYWORD
            | k::UNDEFINED_KEYWORD
            | k::UNIQUE_KEYWORD
            | k::UNKNOWN_KEYWORD
    )
}

fn is_parameter_property_modifier(kind: u16) -> bool {
    u::modifier_to_flag(kind) & 31 != 0
}

fn is_class_member_modifier(kind: u16) -> bool {
    is_parameter_property_modifier(kind) || matches!(kind, k::STATIC_KEYWORD | k::OVERRIDE_KEYWORD | k::ACCESSOR_KEYWORD)
}

fn is_class_member_completion_keyword(kind: u16) -> bool {
    matches!(
        kind,
        k::ABSTRACT_KEYWORD
            | k::ACCESSOR_KEYWORD
            | k::CONSTRUCTOR_KEYWORD
            | k::GET_KEYWORD
            | k::SET_KEYWORD
            | k::ASYNC_KEYWORD
            | k::DECLARE_KEYWORD
            | k::OVERRIDE_KEYWORD
    ) || is_class_member_modifier(kind)
}

fn is_function_like_body_keyword(kind: u16) -> bool {
    matches!(
        kind,
        k::ASYNC_KEYWORD | k::AWAIT_KEYWORD | k::USING_KEYWORD | k::AS_KEYWORD | k::SATISFIES_KEYWORD | k::TYPE_KEYWORD
    ) || !is_contextual_keyword(kind) && !is_class_member_completion_keyword(kind)
}

fn is_type_script_only_keyword(kind: u16) -> bool {
    matches!(
        kind,
        k::ABSTRACT_KEYWORD
            | k::ANY_KEYWORD
            | k::BIG_INT_KEYWORD
            | k::BOOLEAN_KEYWORD
            | k::DECLARE_KEYWORD
            | k::ENUM_KEYWORD
            | k::GLOBAL_KEYWORD
            | k::IMPLEMENTS_KEYWORD
            | k::INFER_KEYWORD
            | k::INTERFACE_KEYWORD
            | k::IS_KEYWORD
            | k::KEY_OF_KEYWORD
            | k::MODULE_KEYWORD
            | k::NAMESPACE_KEYWORD
            | k::NEVER_KEYWORD
            | k::NUMBER_KEYWORD
            | k::OBJECT_KEYWORD
            | k::OVERRIDE_KEYWORD
            | k::PRIVATE_KEYWORD
            | k::PROTECTED_KEYWORD
            | k::PUBLIC_KEYWORD
            | k::READONLY_KEYWORD
            | k::STRING_KEYWORD
            | k::SYMBOL_KEYWORD
            | k::TYPE_KEYWORD
            | k::UNIQUE_KEYWORD
            | k::UNKNOWN_KEYWORD
    )
}

fn keyword_list(filter: Keywords, javascript: bool) -> Vec<u16> {
    (k::BREAK_KEYWORD..=k::DEFER_KEYWORD)
        .filter(|&kind| match filter {
            Keywords::None => false,
            Keywords::All => {
                is_function_like_body_keyword(kind)
                    || matches!(
                        kind,
                        k::DECLARE_KEYWORD | k::MODULE_KEYWORD | k::TYPE_KEYWORD | k::NAMESPACE_KEYWORD | k::ABSTRACT_KEYWORD
                    )
                    || is_type_keyword(kind) && kind != k::UNDEFINED_KEYWORD
            }
            Keywords::FunctionLikeBody => is_function_like_body_keyword(kind),
            Keywords::ClassElement => is_class_member_completion_keyword(kind),
            Keywords::InterfaceElement => kind == k::READONLY_KEYWORD,
            Keywords::ConstructorParameter => is_parameter_property_modifier(kind),
            Keywords::TypeAssertion => is_type_keyword(kind) || kind == k::CONST_KEYWORD,
            Keywords::Type => is_type_keyword(kind),
            Keywords::TypeKeyword => kind == k::TYPE_KEYWORD,
        })
        .filter(|&kind| !javascript || !is_type_script_only_keyword(kind))
        .collect()
}

fn keyword_entry(kind: u16) -> Entry {
    simple_entry(utf16(token_to_string(kind)), "keyword", sort::GLOBALS_OR_KEYWORDS)
}

fn simple_entry(name: Vec<u16>, kind: &'static str, sort_text: &str) -> Entry {
    Entry { name, kind, kind_modifiers: String::new(), sort_text: sort_text.to_string(), replacement: None }
}

pub(crate) fn simple_details(name: &[u16], kind: &'static str) -> Details {
    Details { name: name.to_vec(), kind, display: name.to_vec(), ..Details::default() }
}

/// `isIdentifierText` for a JSX name, which may hold `-` and `:`.
fn is_jsx_identifier_text(name: &[u16], language_version: u32) -> bool {
    let mut decoded = char::decode_utf16(name.iter().copied()).map(|c| c.map_or(0xfffd, |c| c as i32));
    let Some(first) = decoded.next() else { return false };
    chars::is_identifier_start(first, language_version)
        && decoded.all(|c| chars::is_identifier_part(c, language_version) || c == i32::from(b'-') || c == i32::from(b':'))
}

/// `JSON.stringify` of a string.
pub(crate) fn json_quoted(value: &[u16]) -> Vec<u16> {
    let mut out = vec![u16::from(b'"')];
    let mut i = 0;
    while i < value.len() {
        let c = value[i];
        match c {
            34 => out.extend(utf16("\\\"")),
            92 => out.extend(utf16("\\\\")),
            10 => out.extend(utf16("\\n")),
            13 => out.extend(utf16("\\r")),
            9 => out.extend(utf16("\\t")),
            8 => out.extend(utf16("\\b")),
            12 => out.extend(utf16("\\f")),
            0..=31 => out.extend(utf16(&format!("\\u{c:04x}"))),
            0xd800..=0xdbff if value.get(i + 1).is_some_and(|n| (0xdc00..=0xdfff).contains(n)) => {
                out.push(c);
                out.push(value[i + 1]);
                i += 1;
            }
            0xd800..=0xdfff => out.extend(utf16(&format!("\\u{c:04x}"))),
            _ => out.push(c),
        }
        i += 1;
    }
    out.push(34);
    out
}

/// The positions of the line a position is on.
fn line_of(text: &[u16], position: usize) -> usize {
    let mut line = 0;
    let mut i = 0;
    while i < position.min(text.len()) {
        match text[i] {
            13 => {
                if text.get(i + 1) == Some(&10) {
                    if i + 1 >= position {
                        break;
                    }
                    i += 1;
                }
                line += 1;
            }
            10 | 0x2028 | 0x2029 => line += 1,
            _ => {}
        }
        i += 1;
    }
    line
}

// ---- the tree ------------------------------------------------------------------------------------

impl Finder<'_> {
    fn kind(&self, id: NodeId) -> u16 {
        self.cst.kind(id)
    }

    fn parent(&self, id: NodeId) -> NodeId {
        self.cst.parent(id)
    }

    fn start(&self, id: NodeId) -> usize {
        self.cst.start(id)
    }

    fn end(&self, id: NodeId) -> usize {
        self.cst.end(id)
    }

    fn pos(&self, id: NodeId) -> usize {
        self.cst.pos(id)
    }

    /// The first ancestor, itself included, that `test` accepts; `Err` stops the search.
    fn ancestor(&self, mut id: NodeId, test: impl Fn(&Self, NodeId) -> Result<bool, ()>) -> Option<NodeId> {
        loop {
            match test(self, id) {
                Ok(true) => return Some(id),
                Ok(false) => {}
                Err(()) => return None,
            }
            if self.kind(id) == k::SOURCE_FILE {
                return None;
            }
            id = self.parent(id);
        }
    }

    fn same_line(&self, a: usize, b: usize) -> bool {
        line_of(self.text, a) == line_of(self.text, b)
    }

    fn contains_exclusive(&self, id: NodeId, position: usize) -> bool {
        self.pos(id) < position && position < self.end(id)
    }

    fn is_editing(&self, id: NodeId, position: usize) -> bool {
        self.start(id) <= position && position <= self.end(id)
    }

    fn last_token(&mut self, id: NodeId) -> Option<NodeId> {
        self.cst.last_token(id)
    }

    fn has_child(&mut self, id: NodeId, kind: u16) -> bool {
        self.cst.child_of_kind(id, kind).is_some()
    }

    /// `getRelevantTokens`: the token before the position, and the one the completion follows.
    fn relevant_tokens(&mut self, position: usize) -> (Option<NodeId>, Option<NodeId>) {
        let previous = self.cst.preceding_token(position, None, false);
        if let Some(previous_token) = previous {
            let kind = self.kind(previous_token);
            if position <= self.end(previous_token)
                && (kind == k::IDENTIFIER || kind == k::PRIVATE_IDENTIFIER || ferroedit_ts_syntax::scanner::is_keyword(kind))
            {
                let context = self.cst.preceding_token(self.pos(previous_token), None, false);
                return (context, previous);
            }
        }
        (previous, previous)
    }
}

impl<'p> Checker<'p> {
    /// The entries in the order TypeScript's service gives them, sorted by name with the host's
    /// collator.
    pub fn completions_at(
        &mut self,
        file: usize,
        position: usize,
        collate: &dyn Fn(&[u16], &[u16]) -> Ordering,
    ) -> Option<Vec<Entry>> {
        self.semantic_diagnostics(file);
        let program = self.program;
        let source = &program.files[file];
        let mut tree = (*source.tree).clone();
        let written = source.tree.nodes.len();
        let mut finder = Finder { cst: Cst::new(&mut tree, &source.text), file: file as u32, written, text: &source.text, tree: &source.tree };
        let mut entries = self.completion_entries(&mut finder, position)?;
        entries.sort_by(|a, b| a.sort_text.cmp(&b.sort_text).then_with(|| collate(&a.name, &b.name)));
        Some(entries)
    }

    pub fn completion_details_at(&mut self, file: usize, position: usize, name: &[u16]) -> Option<Details> {
        self.semantic_diagnostics(file);
        let program = self.program;
        let source = &program.files[file];
        let mut tree = (*source.tree).clone();
        let written = source.tree.nodes.len();
        let mut finder = Finder { cst: Cst::new(&mut tree, &source.text), file: file as u32, written, text: &source.text, tree: &source.tree };
        self.completion_details(&mut finder, position, name)
    }

    fn completion_entries(&mut self, finder: &mut Finder, position: usize) -> Option<Vec<Entry>> {
        let (_, previous) = finder.relevant_tokens(position);
        if let Some(strings) = self.string_literal_completions(finder, position, previous) {
            return Some(strings);
        }
        if let Some(previous) = previous {
            let parent = finder.parent(previous);
            let kind = finder.kind(previous);
            if matches!(finder.kind(parent), k::BREAK_STATEMENT | k::CONTINUE_STATEMENT)
                && matches!(kind, k::BREAK_KEYWORD | k::CONTINUE_KEYWORD | k::IDENTIFIER)
            {
                let parent = finder.written_node(parent);
                return self.label_completions(parent);
            }
        }
        match self.completion_data(finder, position)? {
            Data::Symbols(data) => self.entries_from_data(finder, *data, position),
            Data::JsDocTagName => {
                let mut entries: Vec<Entry> =
                    JSDOC_TAG_NAMES.iter().map(|n| simple_entry(utf16(n), "keyword", sort::LOCATION_PRIORITY)).collect();
                entries.extend(self.jsdoc_parameter_completions(finder, position, true));
                Some(entries)
            }
            Data::JsDocTag => {
                let mut entries: Vec<Entry> = JSDOC_TAG_NAMES
                    .iter()
                    .map(|n| simple_entry(utf16(&format!("@{n}")), "keyword", sort::LOCATION_PRIORITY))
                    .collect();
                entries.extend(self.jsdoc_parameter_completions(finder, position, false));
                Some(entries)
            }
            Data::JsDocParameterName(tag) => Some(self.jsdoc_parameter_names(tag)),
            Data::Keywords(kinds) => Some(kinds.into_iter().map(keyword_entry).collect()),
        }
    }

    fn label_completions(&mut self, node: Node) -> Option<Vec<Entry>> {
        let mut entries: Vec<Entry> = Vec::new();
        let mut current = node;
        while current.is_some() {
            if u::is_function_like(self.tree(current), current.id) {
                break;
            }
            if self.kind(current) == k::LABELED_STATEMENT {
                let label = self.child(current, F::Label);
                let name = self.text_u16(label).to_vec();
                if !entries.iter().any(|e| e.name == name) {
                    entries.push(simple_entry(name, "label", sort::LOCATION_PRIORITY));
                }
            }
            current = self.parent(current);
        }
        (!entries.is_empty()).then_some(entries)
    }

    // ---- JSDoc ---------------------------------------------------------------------------------

    fn jsdoc_parameter_completions(&mut self, finder: &mut Finder, position: usize, name_only: bool) -> Vec<Entry> {
        let current = finder.cst.token_at(position);
        let kind = finder.kind(current);
        let is_tag = (k::JS_DOC_TAG..=k::JS_DOC_IMPORT_TAG).contains(&kind);
        if !is_tag && kind != k::JS_DOC {
            return Vec::new();
        }
        let doc = if kind == k::JS_DOC { current } else { finder.parent(current) };
        if finder.kind(doc) != k::JS_DOC {
            return Vec::new();
        }
        let function = finder.written_node(finder.parent(doc));
        if !u::is_function_like(self.tree(function), function.id) {
            return Vec::new();
        }
        let javascript = self.is_in_js_file(function);
        let documented = {
            let doc = finder.written_node(doc);
            self.elements(doc, F::Tags)
                .into_iter()
                .filter(|&t| self.kind(t) == k::JS_DOC_PARAMETER_TAG && (self.end(t) as usize) <= position)
                .count()
        };
        let parameters = self.elements(function, F::Parameters);
        let mut entries = Vec::new();
        for (index, &parameter) in parameters.iter().enumerate() {
            if !u::js_doc_parameter_tags(self.tree(parameter), parameter.id).is_empty() {
                continue;
            }
            let name = self.name(parameter);
            let initializer = self.initializer(parameter);
            let rest = self.child(parameter, F::DotDotDotToken).is_some();
            let lines = if self.kind(name) == k::IDENTIFIER {
                let text = self.text_u16(name).to_vec();
                vec![self.jsdoc_parameter_line(text, initializer, rest, javascript, false)]
            } else if index == documented {
                let path = utf16(&format!("param{documented}"));
                if javascript {
                    self.jsdoc_pattern_lines(path, name, initializer, rest)
                } else {
                    vec![self.jsdoc_parameter_line(path, initializer, rest, false, false)]
                }
            } else {
                continue;
            };
            let mut display = Vec::new();
            for (i, line) in lines.iter().enumerate() {
                if i > 0 {
                    display.extend(utf16("\n* "));
                }
                display.extend_from_slice(line);
            }
            if name_only {
                display.remove(0);
            }
            entries.push(simple_entry(display, "parameter", sort::LOCATION_PRIORITY));
        }
        entries
    }

    fn jsdoc_parameter_line(&mut self, mut name: Vec<u16>, initializer: Node, rest: bool, javascript: bool, object: bool) -> Vec<u16> {
        if initializer.is_some() {
            let start = u::token_pos_of_node(self.tree(initializer), self.source(initializer), initializer.id);
            let written = &self.source(initializer)[start..self.end(initializer) as usize];
            let trimmed = trim(written);
            let mut wrapped = vec![u16::from(b'[')];
            wrapped.extend(name);
            if !trimmed.contains(&10) && trimmed.len() <= 80 {
                wrapped.push(u16::from(b'='));
                wrapped.extend_from_slice(trimmed);
            }
            wrapped.push(u16::from(b']'));
            name = wrapped;
        }
        let mut line = utf16("@param ");
        if javascript {
            let mut t = utf16("*");
            if object {
                t = utf16("Object");
            } else if initializer.is_some() {
                let parameter = self.parent(initializer);
                let inferred = self.get_type_of_node(parameter);
                if self.flags(inferred) & (tf::ANY | tf::VOID) == 0 {
                    let function = {
                        let mut current = initializer;
                        while current.is_some() && !u::is_function_like(self.tree(current), current.id) {
                            current = self.parent(current);
                        }
                        current
                    };
                    t = self.type_to_display(inferred, function, 0);
                }
            }
            line.push(u16::from(b'{'));
            if !object && rest {
                line.extend(utf16("..."));
            }
            line.extend(t);
            line.extend(utf16("} "));
        }
        line.extend(name);
        line.push(u16::from(b' '));
        line
    }

    fn jsdoc_pattern_lines(&mut self, path: Vec<u16>, pattern: Node, initializer: Node, rest: bool) -> Vec<Vec<u16>> {
        if self.kind(pattern) == k::OBJECT_BINDING_PATTERN && !rest {
            let root = self.jsdoc_parameter_line(path.clone(), initializer, rest, true, true);
            let mut children = vec![root];
            let mut complete = true;
            for element in self.elements(pattern, F::Elements) {
                let property = self.child(element, F::PropertyName);
                let name = self.name(element);
                let initializer = self.initializer(element);
                let rest = self.child(element, F::DotDotDotToken).is_some();
                if self.kind(name) == k::IDENTIFIER {
                    let property_name = if property.is_some() { self.property_name_text(property) } else { Some(self.text_u16(name).to_vec()) };
                    let Some(property_name) = property_name else {
                        complete = false;
                        break;
                    };
                    let mut full = path.clone();
                    full.push(u16::from(b'.'));
                    full.extend(property_name);
                    children.push(self.jsdoc_parameter_line(full, initializer, rest, true, false));
                } else if property.is_some() {
                    let Some(property_name) = self.property_name_text(property) else {
                        complete = false;
                        break;
                    };
                    let mut full = path.clone();
                    full.push(u16::from(b'.'));
                    full.extend(property_name);
                    children.extend(self.jsdoc_pattern_lines(full, name, initializer, rest));
                } else {
                    complete = false;
                    break;
                }
            }
            if complete {
                return children;
            }
        }
        vec![self.jsdoc_parameter_line(path, initializer, rest, true, false)]
    }

    fn property_name_text(&mut self, name: Node) -> Option<Vec<u16>> {
        match self.kind(name) {
            k::IDENTIFIER | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL => {
                Some(self.text_u16(name).to_vec())
            }
            _ => None,
        }
    }

    fn jsdoc_parameter_names(&mut self, tag: Node) -> Vec<Entry> {
        let tag_name = self.name(tag);
        if self.kind(tag_name) != k::IDENTIFIER {
            return Vec::new();
        }
        let so_far = self.text_u16(tag_name).to_vec();
        let doc = self.parent(tag);
        let function = self.parent(doc);
        if !u::is_function_like(self.tree(function), function.id) {
            return Vec::new();
        }
        let others: Vec<Vec<u16>> = self
            .elements(doc, F::Tags)
            .into_iter()
            .filter(|&t| t != tag && self.kind(t) == k::JS_DOC_PARAMETER_TAG)
            .filter_map(|t| {
                let name = self.name(t);
                (self.kind(name) == k::IDENTIFIER).then(|| self.text_u16(name).to_vec())
            })
            .collect();
        let mut entries = Vec::new();
        for parameter in self.elements(function, F::Parameters) {
            let name = self.name(parameter);
            if self.kind(name) != k::IDENTIFIER {
                continue;
            }
            let text = self.text_u16(name).to_vec();
            if others.contains(&text) || !text.starts_with(&so_far) {
                continue;
            }
            entries.push(simple_entry(text, "parameter", sort::LOCATION_PRIORITY));
        }
        entries
    }

    // ---- entries -------------------------------------------------------------------------------

    fn entries_from_data(&mut self, finder: &mut Finder, mut data: SymbolData, position: usize) -> Option<Vec<Entry>> {
        let file = finder.file;
        if let Some(entries) = self.jsx_closing_tag_completion(finder, data.location) {
            return Some(entries);
        }
        // Cases already written are not offered again.
        if let Some(context) = data.context_token {
            let case_clause = finder.ancestor(context, |f, n| Ok(f.kind(n) == k::CASE_CLAUSE));
            if let Some(case_clause) = case_clause {
                let clause = finder.written_node(case_clause);
                let in_expression = finder.kind(context) == k::CASE_KEYWORD || {
                    let expression = self.expression(clause);
                    finder.ancestor(context, |_, n| Ok(n == expression.id)).is_some()
                };
                if in_expression {
                    let block = self.parent(clause);
                    let tracker = self.case_tracker(block);
                    data.literals.retain(|literal| !tracker.has(literal));
                    for (i, &symbol) in data.symbols.clone().iter().enumerate() {
                        let value = self.symbol(symbol).value_declaration;
                        if value.is_some() && self.kind(value) == k::ENUM_MEMBER {
                            if let Some(constant) = self.constant_value(value) {
                                if tracker.has(&constant) {
                                    data.origins.insert(i, Origin::Ignore);
                                }
                            }
                        }
                    }
                }
            }
        }
        let checked = self.is_checked_file(file);
        if checked && !data.new_identifier && data.symbols.is_empty() && data.keywords == Keywords::None {
            return None;
        }
        let mut entries = Vec::new();
        let mut names = self.entries_from_symbols(finder, &data, position, &mut entries);
        let javascript = !data.jsdoc_type && self.is_javascript(file);
        for kind in keyword_list(data.keywords, javascript) {
            let name = utf16(token_to_string(kind));
            let auto_importable = matches!(
                token_to_string(kind),
                "abstract" | "async" | "await" | "declare" | "module" | "namespace" | "type" | "satisfies" | "as"
            );
            if data.type_only && is_type_keyword(kind) || !data.type_only && auto_importable || !names.contains(&name) {
                names.insert(name);
                entries.push(keyword_entry(kind));
            }
        }
        // `assert` after a module specifier.
        if let Some(context) = data.context_token {
            let parent = finder.parent(context);
            let module_specifier = matches!(finder.kind(parent), k::IMPORT_DECLARATION | k::EXPORT_DECLARATION) && {
                let parent = finder.written_node(parent);
                self.child(parent, F::ModuleSpecifier).id == context
            };
            if module_specifier && finder.same_line(finder.end(context), position) {
                let name = utf16("assert");
                if !names.contains(&name) {
                    names.insert(name);
                    entries.push(keyword_entry(k::ASSERT_KEYWORD));
                }
            }
        }
        for literal in &data.literals {
            let name = self.literal_name(file, literal);
            names.insert(name.clone());
            entries.push(simple_entry(name, "string", sort::LOCATION_PRIORITY));
        }
        if !checked {
            self.javascript_identifiers(finder, data.location, &mut names, &mut entries);
        }
        Some(entries)
    }

    pub(crate) fn is_javascript(&self, file: u32) -> bool {
        let tree = &self.program.files[file as usize].tree;
        tree.node(tree.root).flags & ferroedit_ts_syntax::ast::flags::JAVASCRIPT_FILE != 0
    }

    /// `isCheckedFile`
    fn is_checked_file(&self, file: u32) -> bool {
        if !self.is_javascript(file) {
            return true;
        }
        let tree = &self.program.files[file as usize].tree;
        match tree.check_js_directive {
            Some(directive) => directive.enabled,
            None => self.program.options.check_js == Some(true),
        }
    }

    fn jsx_closing_tag_completion(&mut self, finder: &mut Finder, location: NodeId) -> Option<Vec<Entry>> {
        let closing = finder.ancestor(location, |f, n| match f.kind(n) {
            k::JSX_CLOSING_ELEMENT => Ok(true),
            k::SLASH_TOKEN | k::GREATER_THAN_TOKEN | k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION => Ok(false),
            _ => Err(()),
        })?;
        let has_bracket = finder.has_child(closing, k::GREATER_THAN_TOKEN);
        let element = finder.written_node(finder.parent(closing));
        let opening = self.child(element, F::OpeningElement);
        let tag = self.child(opening, F::TagName);
        let start = u::token_pos_of_node(self.tree(tag), self.source(tag), tag.id);
        let mut name = self.source(tag)[start..self.end(tag) as usize].to_vec();
        if !has_bracket {
            name.push(u16::from(b'>'));
        }
        Some(vec![simple_entry(name, "class", sort::LOCATION_PRIORITY)])
    }

    fn entries_from_symbols(
        &mut self,
        finder: &mut Finder,
        data: &SymbolData,
        position: usize,
        entries: &mut Vec<Entry>,
    ) -> HashSet<Vec<u16>> {
        let closest = self.closest_symbol_declaration(finder, data.context_token, data.location);
        let file = finder.file;
        // Whether a name, once offered, hides later ones.
        let mut uniques: HashMap<Vec<u16>, bool> = HashMap::default();
        self.at_this_token = is_this_type_token(finder, data.location);
        for (i, &symbol) in data.symbols.iter().enumerate() {
            let origin = data.origins.get(&i);
            let Some((name, needs_conversion)) = self.completion_name(symbol, origin, data.kind, data.jsx_identifier) else {
                continue;
            };
            if uniques.get(&name) == Some(&true) || data.kind == Kind::Global && !self.should_include(finder, data, closest, symbol) {
                continue;
            }
            if !data.type_only && self.is_javascript(file) && self.appears_type_only(symbol) {
                continue;
            }
            let original = data.sort.get(&symbol).copied().unwrap_or(sort::LOCATION_PRIORITY);
            let sort_text = if self.is_deprecated_completion(symbol) { format!("z{original}") } else { original.to_string() };
            // Entries that would insert more than their name are left out.
            if (needs_conversion || origin == Some(&Origin::SymbolMember)) && data.property_access.is_some() {
                continue;
            }
            if data.jsx_initializer {
                continue;
            }
            let location = self.location_for_display(finder, data.location);
            let kind = self.symbol_kind(symbol, location);
            let kind_modifiers = self.symbol_modifiers(symbol);
            let shadows = matches!(origin, None | Some(Origin::TypeOnlyAlias))
                && !(self.get_parent_of_symbol(symbol) == 0
                    && !self.symbol(symbol).declarations.iter().any(|d| d.file == file));
            uniques.insert(name.clone(), shadows);
            entries.push(Entry { name, kind, kind_modifiers, sort_text, replacement: None });
        }
        self.at_this_token = false;
        let _ = position;
        uniques.into_keys().collect()
    }

    /// A node standing for the location where a symbol is displayed.
    fn location_for_display(&self, finder: &Finder, location: NodeId) -> Node {
        if (location as usize) < finder.written {
            finder.node(location)
        } else {
            finder.node(finder.tree.root)
        }
    }

    fn completion_name(&mut self, symbol: SymbolId, origin: Option<&Origin>, kind: Kind, jsx: bool) -> Option<(Vec<u16>, bool)> {
        let name = match origin {
            Some(Origin::Ignore) => return None,
            Some(Origin::Computed(name)) => name.clone(),
            _ => self.symbol_name(symbol),
        };
        let flags = self.symbol(symbol).flags;
        if flags & sf::MODULE != 0 && name.first().is_some_and(|&c| c == u16::from(b'"') || c == u16::from(b'\''))
            || name.starts_with(&utf16("__@"))
        {
            return None;
        }
        let variant = u32::from(jsx);
        let identifier = if variant == 1 {
            is_jsx_identifier_text(&name, self.program.options.emit_script_target())
        } else {
            chars::is_identifier_text(&name, self.program.options.emit_script_target())
        };
        let value = self.symbol(symbol).value_declaration;
        if identifier || value.is_some() && self.is_private_identifier_class_element_declaration(value) {
            return Some((name, false));
        }
        if flags & sf::ALIAS != 0 {
            return Some((name, true));
        }
        match kind {
            Kind::MemberLike => matches!(origin, Some(Origin::Computed(_))).then_some((name, false)),
            Kind::ObjectPropertyDeclaration => Some((json_quoted(&name), false)),
            Kind::PropertyAccess | Kind::Global => (name.first() != Some(&32)).then_some((name, true)),
            Kind::None | Kind::String => Some((name, false)),
        }
    }

    fn should_include(&mut self, finder: &mut Finder, data: &SymbolData, closest: Option<Node>, symbol: SymbolId) -> bool {
        let location = data.location;
        let location_parent = finder.parent(location);
        if location != finder.cst.root() && finder.kind(location_parent) == k::EXPORT_ASSIGNMENT {
            return true;
        }
        let value = self.symbol(symbol).value_declaration;
        if let Some(closest) = closest {
            if self.kind(closest) == k::VARIABLE_DECLARATION {
                if value == closest {
                    return false;
                }
                let name = self.name(closest);
                if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN)
                    && self.elements(name, F::Elements).contains(&value)
                {
                    return false;
                }
            }
        }
        let declaration = if value.is_some() { value } else { self.symbol(symbol).declarations.first().copied().unwrap_or(Node::NONE) };
        if let Some(closest) = closest {
            if declaration.is_some() {
                let parent = self.parent(closest);
                if self.kind(closest) == k::PARAMETER && self.kind(declaration) == k::PARAMETER {
                    if let Some((_, end, _)) = self.list_info(parent, F::Parameters) {
                        if declaration.file == closest.file && self.pos(declaration) >= self.pos(closest) && (self.pos(declaration) as usize) < end {
                            return false;
                        }
                    }
                } else if self.kind(closest) == k::TYPE_PARAMETER && self.kind(declaration) == k::TYPE_PARAMETER {
                    if closest == declaration && data.context_token.is_some_and(|c| finder.kind(c) == k::EXTENDS_KEYWORD) {
                        return false;
                    }
                    if self.is_in_type_parameter_default(finder, data.context_token) && self.kind(parent) != k::INFER_TYPE {
                        if let Some((_, end, _)) = self.list_info(parent, F::TypeParameters) {
                            if declaration.file == closest.file && self.pos(declaration) >= self.pos(closest) && (self.pos(declaration) as usize) < end {
                                return false;
                            }
                        }
                    }
                }
            }
        }
        let origin = self.skip_alias_symbol(symbol);
        let external = self.program.files[finder.file as usize].tree.external_module_indicator != 0;
        if external
            && !self.program.options.allow_umd_global_access
            && data.sort.get(&symbol) == Some(&sort::GLOBALS_OR_KEYWORDS)
            && data.sort.get(&origin) == Some(&sort::LOCATION_PRIORITY)
        {
            return false;
        }
        let mut all = self.symbol(symbol).flags;
        all |= self.combined_local_and_export_flags(origin);
        if self.is_in_right_side_of_import_equals(finder, location) {
            return all & sf::NAMESPACE != 0;
        }
        if data.type_only {
            let mut seen = HashSet::default();
            return self.can_be_referenced_at_type_location(symbol, &mut seen);
        }
        all & sf::VALUE != 0
    }

    pub(crate) fn appears_type_only(&mut self, symbol: SymbolId) -> bool {
        let resolved = self.skip_alias_symbol(symbol);
        let flags = self.combined_local_and_export_flags(resolved);
        let first = self.symbol(symbol).declarations.first().copied();
        flags & sf::VALUE == 0 && (!first.is_some_and(|d| self.is_in_js_file(d)) || flags & sf::TYPE != 0)
    }

    pub(crate) fn skip_alias_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        if self.symbol(symbol).flags & sf::ALIAS != 0 {
            self.resolve_alias(symbol)
        } else {
            symbol
        }
    }

    pub(crate) fn is_deprecated_completion(&mut self, symbol: SymbolId) -> bool {
        let resolved = self.skip_alias_symbol(symbol);
        let declarations = self.symbol(resolved).declarations.to_vec();
        !declarations.is_empty() && declarations.into_iter().all(|d| self.has_deprecated_modifier(d))
    }

    fn can_be_referenced_at_type_location(&mut self, symbol: SymbolId, seen: &mut HashSet<SymbolId>) -> bool {
        let export = self.symbol(symbol).export_symbol;
        let target = self.skip_alias_symbol(if export != 0 { export } else { symbol });
        for candidate in [symbol, target] {
            if self.symbol(candidate).flags & sf::TYPE != 0 || candidate == self.unknown_symbol {
                return true;
            }
            if self.symbol(candidate).flags & sf::MODULE != 0 && seen.insert(candidate) {
                let exports = self.get_exports_of_module(candidate);
                for export in self.table_symbols(exports) {
                    if self.can_be_referenced_at_type_location(export, seen) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn closest_symbol_declaration(&mut self, finder: &mut Finder, context: Option<NodeId>, location: NodeId) -> Option<Node> {
        let context = context?;
        let stops = |f: &Finder, n: NodeId| {
            let kind = f.kind(n);
            let parent = f.parent(n);
            let parent_kind = f.kind(parent);
            let function_block = kind == k::BLOCK && u::is_function_like_kind(parent_kind);
            let arrow_body = parent_kind == k::ARROW_FUNCTION
                && (kind == k::EQUALS_GREATER_THAN_TOKEN || f.tree.child(parent, F::Body) == n);
            function_block || arrow_body || matches!(kind, k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN)
        };
        let closest = finder.ancestor(context, |f, n| {
            if stops(f, n) {
                return Err(());
            }
            Ok(matches!(f.kind(n), k::PARAMETER | k::TYPE_PARAMETER) && f.kind(f.parent(n)) != k::INDEX_SIGNATURE)
        });
        let closest = closest.or_else(|| {
            finder.ancestor(location, |f, n| {
                if stops(f, n) {
                    return Err(());
                }
                Ok(f.kind(n) == k::VARIABLE_DECLARATION)
            })
        });
        closest.map(|n| finder.written_node(n))
    }

    fn is_in_type_parameter_default(&mut self, finder: &Finder, context: Option<NodeId>) -> bool {
        let Some(context) = context else { return false };
        let mut node = context;
        let mut parent = finder.parent(context);
        while node != finder.tree.root {
            if finder.kind(parent) == k::TYPE_PARAMETER {
                return finder.tree.child(parent, F::Default) == node || finder.kind(node) == k::EQUALS_TOKEN;
            }
            node = parent;
            parent = finder.parent(parent);
        }
        false
    }

    fn is_in_right_side_of_import_equals(&self, finder: &Finder, mut location: NodeId) -> bool {
        if location == finder.tree.root {
            return false;
        }
        while finder.kind(finder.parent(location)) == k::QUALIFIED_NAME {
            location = finder.parent(location);
        }
        let parent = finder.parent(location);
        finder.kind(parent) == k::IMPORT_EQUALS_DECLARATION && finder.tree.child(parent, F::ModuleReference) == location
    }

    // ---- case clauses --------------------------------------------------------------------------

    fn constant_value(&mut self, member: Node) -> Option<Literal> {
        match self.get_enum_member_value(member).value? {
            LiteralValue::String(atom) => Some(Literal::String(self.atoms.get(atom).to_vec())),
            LiteralValue::Number(n) => Some(Literal::Number(n)),
            LiteralValue::BigInt(negative, atom) => Some(Literal::BigInt(negative, self.atoms.get(atom).to_vec())),
        }
    }

    pub(crate) fn case_tracker(&mut self, block: Node) -> CaseTracker {
        let mut tracker = CaseTracker::default();
        for clause in self.elements(block, F::Clauses) {
            if self.kind(clause) == k::DEFAULT_CLAUSE {
                continue;
            }
            let written = self.expression(clause);
            let mut expression = written;
            while self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
                expression = self.expression(expression);
            }
            match self.kind(expression) {
                k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL => tracker.strings.push(self.text_u16(expression).to_vec()),
                k::NUMERIC_LITERAL => {
                    let text = String::from_utf16_lossy(self.text_u16(expression));
                    tracker.numbers.push(parse_int(&text));
                }
                k::BIG_INT_LITERAL => {
                    let text = self.text_u16(expression);
                    let digits = text.strip_suffix(&[u16::from(b'n')]).unwrap_or(text);
                    tracker.big_ints.push(digits.to_vec());
                }
                k::REGULAR_EXPRESSION_LITERAL => {}
                _ => {
                    let symbol = self.get_symbol_at_location(written);
                    if symbol != 0 {
                        let value = self.symbol(symbol).value_declaration;
                        if value.is_some() && self.kind(value) == k::ENUM_MEMBER {
                            match self.constant_value(value) {
                                Some(Literal::String(s)) => tracker.strings.push(s),
                                Some(Literal::Number(n)) => tracker.numbers.push(n),
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        tracker
    }

    // ---- literals ------------------------------------------------------------------------------

    /// `quote`: with the quotes the file's imports use.
    fn quote(&self, file: u32, value: &[u16]) -> Vec<u16> {
        let source = &self.program.files[file as usize];
        let single = source.imports.first().is_some_and(|&import| {
            let start = u::token_pos_of_node(&source.tree, &source.text, import);
            source.text.get(start) == Some(&u16::from(b'\''))
        });
        let quoted = json_quoted(value);
        if !single {
            return quoted;
        }
        let inner = &quoted[1..quoted.len() - 1];
        let mut out = vec![u16::from(b'\'')];
        let mut i = 0;
        while i < inner.len() {
            if inner[i] == 92 && inner.get(i + 1) == Some(&34) {
                out.push(34);
                i += 2;
                continue;
            }
            if inner[i] == 39 {
                out.push(92);
            }
            out.push(inner[i]);
            i += 1;
        }
        out.push(39);
        out
    }

    fn literal_name(&mut self, file: u32, literal: &Literal) -> Vec<u16> {
        match literal {
            Literal::String(s) => self.quote(file, s),
            Literal::Number(n) => {
                if n.is_finite() {
                    number_to_string(*n)
                } else {
                    utf16("null")
                }
            }
            Literal::BigInt(negative, digits) => {
                let mut out = if *negative { utf16("-") } else { Vec::new() };
                out.extend_from_slice(digits);
                out.push(u16::from(b'n'));
                out
            }
        }
    }

    fn javascript_identifiers(&mut self, finder: &mut Finder, location: NodeId, names: &mut HashSet<Vec<u16>>, entries: &mut Vec<Entry>) {
        let file = finder.file;
        let at = finder.pos(location);
        let source = &self.program.files[file as usize];
        let mut table: Vec<(Vec<u16>, isize)> = Vec::new();
        let mut index: HashMap<Vec<u16>, usize> = HashMap::default();
        name_table(&source.tree, source.tree.root, &mut |text, pos| match index.get(&text) {
            Some(&i) => table[i].1 = -1,
            None => {
                index.insert(text.clone(), table.len());
                table.push((text, pos as isize));
            }
        });
        for (mut name, pos) in table {
            // Identifiers carry TypeScript's escaped text.
            if name.starts_with(&[95, 95, 95]) {
                name.remove(0);
            }
            if pos == at as isize || names.contains(&name) || !chars::is_identifier_text(&name, self.program.options.emit_script_target()) {
                continue;
            }
            names.insert(name.clone());
            entries.push(simple_entry(name, "warning", sort::JAVASCRIPT_IDENTIFIERS));
        }
    }

    // ---- details -------------------------------------------------------------------------------

    fn completion_details(&mut self, finder: &mut Finder, position: usize, name: &[u16]) -> Option<Details> {
        let (context, previous) = finder.relevant_tokens(position);
        if let Some(previous) = previous {
            if finder.is_in_string(position, previous) {
                return self.string_literal_completion_details(finder, position, previous, name);
            }
        }
        let _ = context;
        let keyword = || {
            let token = string_to_token(name)?;
            (k::BREAK_KEYWORD..=k::DEFER_KEYWORD).contains(&token).then(|| simple_details(name, "keyword"))
        };
        match self.completion_data(finder, position) {
            None => keyword(),
            Some(Data::JsDocTagName) | Some(Data::JsDocTag) => Some(Details { name: name.to_vec(), display: name.to_vec(), ..Details::default() }),
            Some(Data::JsDocParameterName(_)) => Some(simple_details(name, "parameter")),
            Some(Data::Keywords(kinds)) => {
                kinds.iter().any(|&kind| utf16(token_to_string(kind)) == name).then(|| simple_details(name, "keyword"))
            }
            Some(Data::Symbols(data)) => {
                let file = finder.file;
                for literal in &data.literals {
                    if self.literal_name(file, literal) == name {
                        return Some(simple_details(name, "string"));
                    }
                }
                for (i, &symbol) in data.symbols.iter().enumerate() {
                    let origin = data.origins.get(&i);
                    let Some((found, _)) = self.completion_name(symbol, origin, data.kind, data.jsx_identifier) else {
                        continue;
                    };
                    if found != name || origin == Some(&Origin::TypeOnlyAlias) {
                        continue;
                    }
                    let symbol_name = self.symbol_name(symbol);
                    // A `this` written as a type shows as itself, whatever is picked.
                    if is_this_type_token(finder, data.location) {
                        let kind_modifiers = self.symbol_modifiers(symbol);
                        let display = utf16("this");
                        return Some(Details { name: symbol_name, kind: "primitive type", kind_modifiers, display, ..Details::default() });
                    }
                    let mut location = self.location_for_display(finder, data.location);
                    let enclosing = finder.written_node(data.location);
                    // The `<` of a tag asks for the call the tag makes, as its name does.
                    if data.location as usize >= finder.written
                        && finder.kind(data.location) == k::LESS_THAN_TOKEN
                        && self.is_jsx_opening_like(enclosing)
                    {
                        location = self.child(enclosing, F::TagName);
                    }
                    return Some(self.details_of_symbol(symbol, symbol_name, enclosing, location));
                }
                keyword()
            }
        }
    }

    pub(crate) fn details_of_symbol(&mut self, symbol: SymbolId, name: Vec<u16>, enclosing: Node, location: Node) -> Details {
        let (display, documentation, tags, kind) = self.completion_display(symbol, enclosing, location);
        let kind_modifiers = self.symbol_modifiers(symbol);
        Details { name, kind, kind_modifiers, display, documentation, tags }
    }

    // ---- data ----------------------------------------------------------------------------------

    fn completion_data(&mut self, finder: &mut Finder, position: usize) -> Option<Data> {
        let file = finder.file;
        let current = finder.cst.token_at(position);
        let mut jsdoc_type = false;
        let mut jsdoc_import = false;
        if finder.is_in_comment(position) {
            if finder.ancestor(current, |f, n| Ok(f.kind(n) == k::JS_DOC)).is_some() {
                if position > 0 && finder.text.get(position - 1) == Some(&u16::from(b'@')) {
                    return Some(Data::JsDocTagName);
                }
                let mut line_start = position;
                while line_start > 0 && !chars::is_line_break(i32::from(finder.text[line_start - 1])) {
                    line_start -= 1;
                }
                let plain = finder.text[line_start..position].iter().all(|&c| {
                    c == u16::from(b'*') || c == u16::from(b'|') || c == u16::from(b'(') || c == u16::from(b'/') || c == u16::from(b')')
                        || char::from_u32(u32::from(c)).is_some_and(|c| chars::is_white_space_like(c as i32))
                });
                if plain {
                    return Some(Data::JsDocTag);
                }
            }
            let tag = finder.ancestor(current, |f, n| {
                let kind = f.kind(n);
                if (k::JS_DOC_TAG..=k::JS_DOC_IMPORT_TAG).contains(&kind) && f.pos(n) <= position && position <= f.end(n) {
                    Ok(true)
                } else if kind == k::JS_DOC {
                    Err(())
                } else {
                    Ok(false)
                }
            });
            if let Some(tag) = tag {
                let tag = finder.written_node(tag);
                let tag_name = self.child(tag, F::TagName);
                if (self.pos(tag_name) as usize) <= position && position <= self.end(tag_name) as usize {
                    return Some(Data::JsDocTagName);
                }
                if self.kind(tag) == k::JS_DOC_IMPORT_TAG {
                    jsdoc_import = true;
                } else {
                    let expression = self.type_expression_of_tag(tag);
                    if expression.is_some() {
                        let parent = finder.parent(current);
                        let is_name = self.is_declaration_name_token(finder, current)
                            || finder.kind(parent) == k::JS_DOC_PROPERTY_TAG && finder.tree.child(parent, F::Name) == current;
                        if !is_name {
                            jsdoc_type = finder.is_editing(expression.id, position);
                        }
                    }
                    if !jsdoc_type && self.kind(tag) == k::JS_DOC_PARAMETER_TAG {
                        let name = self.name(tag);
                        if self.node_is_missing(name) || (self.pos(name) as usize) <= position && position <= self.end(name) as usize {
                            return Some(Data::JsDocParameterName(tag));
                        }
                    }
                }
            }
            if !jsdoc_type && !jsdoc_import {
                return None;
            }
        }
        let javascript_only = !jsdoc_type && !jsdoc_import && self.is_javascript(file);
        let (context, previous) = finder.relevant_tokens(position);
        let mut context = context;
        let mut node = current;
        let mut property_access = None;
        let mut right_of_dot = false;
        let mut right_of_question_dot = false;
        let mut right_of_open_tag = false;
        let mut starting_close_tag = false;
        let mut jsx_initializer = false;
        let mut jsx_identifier = false;
        let mut location = finder.cst.touching_node(position);
        let mut keywords = Keywords::None;
        if let Some(token) = context {
            let import = self.import_statement_completion(finder, token);
            if let Some(keyword) = import.keyword {
                if import.keyword_only {
                    return Some(Data::Keywords(vec![keyword]));
                }
                keywords = Keywords::TypeKeyword;
            }
            if !import.has_replacement && self.is_completion_list_blocker(finder, token, location, previous, position) {
                return (keywords != Keywords::None).then(|| Data::Keywords(keyword_list(keywords, javascript_only)));
            }
            let mut token = token;
            let mut parent = finder.parent(token);
            if matches!(finder.kind(token), k::DOT_TOKEN | k::QUESTION_DOT_TOKEN) {
                right_of_dot = finder.kind(token) == k::DOT_TOKEN;
                right_of_question_dot = finder.kind(token) == k::QUESTION_DOT_TOKEN;
                match finder.kind(parent) {
                    k::PROPERTY_ACCESS_EXPRESSION => {
                        property_access = Some(parent);
                        node = finder.tree.child(parent, F::Expression);
                        let mut leftmost = parent;
                        while matches!(finder.kind(leftmost), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
                            leftmost = finder.tree.child(leftmost, F::Expression);
                        }
                        let leftmost = finder.node(leftmost);
                        if self.node_is_missing(leftmost) {
                            return None;
                        }
                        let callee = finder.kind(node) == k::CALL_EXPRESSION || u::is_function_like_kind(finder.kind(node));
                        if callee && finder.end(node) == finder.pos(token) {
                            let children = finder.cst.children(node);
                            if children.last().is_some_and(|&c| finder.kind(c) != k::CLOSE_PAREN_TOKEN) {
                                return None;
                            }
                        }
                    }
                    k::QUALIFIED_NAME => node = finder.tree.child(parent, F::Left),
                    k::MODULE_DECLARATION => node = finder.tree.child(parent, F::Name),
                    k::IMPORT_TYPE => node = parent,
                    k::META_PROPERTY => {
                        node = finder.cst.first_token(parent)?;
                    }
                    _ => return None,
                }
            } else {
                if finder.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
                    token = parent;
                    parent = finder.parent(parent);
                }
                if finder.parent(current) == location {
                    match finder.kind(current) {
                        k::GREATER_THAN_TOKEN => {
                            if matches!(finder.kind(finder.parent(current)), k::JSX_ELEMENT | k::JSX_OPENING_ELEMENT) {
                                location = current;
                            }
                        }
                        k::SLASH_TOKEN => {
                            if finder.kind(finder.parent(current)) == k::JSX_SELF_CLOSING_ELEMENT {
                                location = current;
                            }
                        }
                        _ => {}
                    }
                }
                let previous_kind = previous.map(|p| finder.kind(p));
                match finder.kind(parent) {
                    k::JSX_CLOSING_ELEMENT => {
                        if finder.kind(token) == k::SLASH_TOKEN {
                            starting_close_tag = true;
                            location = token;
                        }
                    }
                    k::BINARY_EXPRESSION | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_ELEMENT | k::JSX_OPENING_ELEMENT => {
                        let binary = finder.kind(parent) == k::BINARY_EXPRESSION;
                        let may_be_tag = !binary || {
                            let left = finder.tree.child(parent, F::Left);
                            let left = finder.node(left);
                            self.node_is_missing(left)
                        };
                        if may_be_tag {
                            jsx_identifier = true;
                            if finder.kind(token) == k::LESS_THAN_TOKEN {
                                right_of_open_tag = true;
                                location = token;
                            }
                        }
                    }
                    k::JSX_EXPRESSION | k::JSX_SPREAD_ATTRIBUTE => {
                        if previous_kind == Some(k::CLOSE_BRACE_TOKEN)
                            || previous_kind == Some(k::IDENTIFIER)
                                && previous.is_some_and(|p| finder.kind(finder.parent(p)) == k::JSX_ATTRIBUTE)
                        {
                            jsx_identifier = true;
                        }
                    }
                    k::JSX_ATTRIBUTE => {
                        let initializer = finder.tree.child(parent, F::Initializer);
                        if previous == Some(initializer) && finder.end(initializer) < position {
                            jsx_identifier = true;
                        } else {
                            match previous_kind {
                                Some(k::EQUALS_TOKEN) => jsx_initializer = true,
                                Some(k::IDENTIFIER) => {
                                    jsx_identifier = true;
                                    if previous.is_some_and(|p| finder.parent(p) != parent)
                                        && initializer == 0
                                        && finder.has_child(parent, k::EQUALS_TOKEN)
                                    {
                                        jsx_initializer = true;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            context = Some(token);
        }
        let type_only = jsdoc_type
            || jsdoc_import
            || !self.is_context_value_location(finder, context)
                && (context.is_some_and(|c| self.is_possibly_type_argument_position(finder, c))
                    || u::is_part_of_type_node(finder.tree, finder.written_node(location).id) && (location as usize) < finder.written
                    || self.is_context_type_location(finder, context));
        let mut data = SymbolData {
            symbols: Vec::new(),
            origins: HashMap::default(),
            sort: HashMap::default(),
            kind: Kind::None,
            new_identifier: false,
            location,
            keywords,
            literals: Vec::new(),
            context_token: context,
            property_access,
            jsx_initializer,
            jsdoc_type,
            type_only,
            jsx_identifier,
        };
        if right_of_dot || right_of_question_dot {
            self.member_symbols(finder, &mut data, node, position, right_of_dot, right_of_question_dot);
        } else if right_of_open_tag {
            let at = self.location_for_display(finder, location);
            data.symbols = self.jsx_intrinsic_tag_names_at(at);
            self.global_symbols(finder, &mut data, previous, position)?;
            data.kind = Kind::Global;
            data.keywords = Keywords::None;
        } else if starting_close_tag {
            let element = finder.written_node(finder.parent(finder.parent(context?)));
            let opening = self.child(element, F::OpeningElement);
            let tag = self.child(opening, F::TagName);
            let symbol = self.get_symbol_at_location(tag);
            if symbol != 0 {
                data.symbols = vec![symbol];
            }
            data.kind = Kind::Global;
            data.keywords = Keywords::None;
        } else if self.global_symbols(finder, &mut data, previous, position).is_none() {
            return (data.keywords != Keywords::None).then(|| Data::Keywords(keyword_list(data.keywords, javascript_only)));
        }
        if let Some(previous) = previous {
            let contextual = self.completion_contextual_type(finder, previous, position);
            let string_like = matches!(finder.kind(previous), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL);
            if let Some(contextual) = contextual {
                if !string_like && !data.jsx_identifier {
                    let types = if self.flags(contextual) & tf::UNION != 0 { self.types_of(contextual).to_vec() } else { vec![contextual] };
                    for t in types {
                        let flags = self.flags(t);
                        if flags & (tf::STRING_LITERAL | tf::NUMBER_LITERAL | tf::BIG_INT_LITERAL) != 0 && flags & tf::ENUM_LITERAL == 0 {
                            if let Some(literal) = self.literal_of_type(t) {
                                data.literals.push(literal);
                            }
                        }
                    }
                }
            }
        }
        Some(Data::Symbols(Box::new(data)))
    }

    pub(crate) fn literal_of_type(&mut self, t: TypeId) -> Option<Literal> {
        match self.literal_value(t).cloned()? {
            LiteralValue::String(atom) => Some(Literal::String(self.atoms.get(atom).to_vec())),
            LiteralValue::Number(n) => Some(Literal::Number(n)),
            LiteralValue::BigInt(negative, atom) => Some(Literal::BigInt(negative, self.atoms.get(atom).to_vec())),
        }
    }

    fn type_expression_of_tag(&mut self, tag: Node) -> Node {
        let expression = match self.kind(tag) {
            k::JS_DOC_TEMPLATE_TAG => self.child(tag, F::Constraint),
            k::JS_DOC_AUGMENTS_TAG | k::JS_DOC_IMPLEMENTS_TAG => return self.child(tag, F::Class),
            k::JS_DOC_PARAMETER_TAG
            | k::JS_DOC_PROPERTY_TAG
            | k::JS_DOC_RETURN_TAG
            | k::JS_DOC_TYPEDEF_TAG
            | k::JS_DOC_THROWS_TAG
            | k::JS_DOC_SATISFIES_TAG
            | k::JS_DOC_TYPE_TAG => self.child(tag, F::TypeExpression),
            _ => Node::NONE,
        };
        if expression.is_some() && self.kind(expression) == k::JS_DOC_TYPE_EXPRESSION {
            expression
        } else {
            Node::NONE
        }
    }

    fn is_declaration_name_token(&self, finder: &Finder, token: NodeId) -> bool {
        (token as usize) < finder.written && self.is_declaration_name_node(finder.node(token))
    }

    fn is_context_value_location(&mut self, finder: &Finder, context: Option<NodeId>) -> bool {
        let Some(context) = context else { return false };
        let parent = finder.parent(context);
        match finder.kind(context) {
            k::TYPE_OF_KEYWORD => matches!(finder.kind(parent), k::TYPE_QUERY | k::TYPE_OF_EXPRESSION),
            k::ASSERTS_KEYWORD => finder.kind(parent) == k::TYPE_PREDICATE,
            _ => false,
        }
    }

    fn is_context_type_location(&mut self, finder: &Finder, context: Option<NodeId>) -> bool {
        let Some(context) = context else { return false };
        let parent = finder.kind(finder.parent(context));
        match finder.kind(context) {
            k::COLON_TOKEN => {
                matches!(parent, k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::PARAMETER | k::VARIABLE_DECLARATION)
                    || u::is_function_like_kind(parent)
            }
            k::EQUALS_TOKEN => matches!(parent, k::TYPE_ALIAS_DECLARATION | k::TYPE_PARAMETER),
            k::AS_KEYWORD => parent == k::AS_EXPRESSION,
            k::LESS_THAN_TOKEN => matches!(parent, k::TYPE_REFERENCE | k::TYPE_ASSERTION_EXPRESSION),
            k::EXTENDS_KEYWORD => parent == k::TYPE_PARAMETER,
            k::SATISFIES_KEYWORD => parent == k::SATISFIES_EXPRESSION,
            _ => false,
        }
    }

    fn is_possibly_type_argument_position(&mut self, finder: &mut Finder, token: NodeId) -> bool {
        let Some((called, arguments)) = finder.possible_type_arguments(token) else { return false };
        let node = finder.written_node(called);
        // A declaration's own type parameter list is not a use of it.
        if self.is_declaration_name_node(node) {
            return false;
        }
        if u::is_part_of_type_node(finder.tree, node.id) {
            return true;
        }
        if !self.possible_generic_signatures(node, arguments).is_empty() {
            return true;
        }
        self.is_possibly_type_argument_position(finder, called)
    }

    // ---- member completion ---------------------------------------------------------------------

    fn member_symbols(
        &mut self,
        finder: &mut Finder,
        data: &mut SymbolData,
        node_id: NodeId,
        position: usize,
        right_of_dot: bool,
        right_of_question_dot: bool,
    ) {
        data.kind = Kind::PropertyAccess;
        if (node_id as usize) >= finder.written {
            // The `new` or `import` before a meta property's dot.
            let meta = finder.parent(node_id);
            if (meta as usize) < finder.written && finder.kind(meta) == k::META_PROPERTY {
                let meta = finder.node(meta);
                let t = self.check_meta_property_keyword(meta);
                let t = self.remove_optional_type_marker(t);
                let name = self.name(meta);
                self.add_type_properties(finder, data, name, t, position, right_of_question_dot);
            }
            return;
        }
        let node = finder.node(node_id);
        let parent = self.parent(node);
        let import_type = self.kind(node) == k::IMPORT_TYPE && {
            let argument = self.child(node, F::Argument);
            self.kind(argument) == k::LITERAL_TYPE
        };
        let type_location = import_type && self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_OF == 0
            || u::is_part_of_type_node(finder.tree, parent.id)
            || data.context_token.is_some_and(|c| self.is_possibly_type_argument_position(finder, c));
        let right_of_import_equals = self.is_in_right_side_of_import_equals(finder, node.id);
        let entity = matches!(self.kind(node), k::IDENTIFIER | k::QUALIFIED_NAME);
        if entity || import_type || self.kind(node) == k::PROPERTY_ACCESS_EXPRESSION {
            let namespace_name = self.kind(parent) == k::MODULE_DECLARATION;
            if namespace_name {
                data.new_identifier = true;
            }
            let symbol = self.get_symbol_at_location(node);
            if symbol != 0 {
                let symbol = self.skip_alias_symbol(symbol);
                if self.symbol(symbol).flags & (sf::MODULE | sf::ENUM) != 0 {
                    let exports = self.get_exports_of_module(symbol);
                    let exports: Vec<SymbolId> = self
                        .table_symbols(exports)
                        .into_iter()
                        .filter(|&s| !self.is_reserved_member_name(self.symbol(s).name))
                        .collect();
                    let access_node = if import_type { node } else { parent };
                    for export in exports {
                        let name = self.symbol(export).name;
                        let valid = if namespace_name {
                            let declarations = self.symbol(export).declarations.to_vec();
                            self.symbol(export).flags & sf::NAMESPACE != 0 && !declarations.iter().all(|&d| self.parent(d) == parent)
                        } else if right_of_import_equals {
                            let mut seen = HashSet::default();
                            self.can_be_referenced_at_type_location(export, &mut seen)
                                || self.is_valid_property_access(access_node, name)
                        } else if type_location || data.jsdoc_type {
                            let mut seen = HashSet::default();
                            self.can_be_referenced_at_type_location(export, &mut seen)
                        } else {
                            self.is_valid_property_access(access_node, name)
                        };
                        if valid {
                            data.symbols.push(export);
                        }
                    }
                    if !type_location
                        && !data.jsdoc_type
                        && self
                            .symbol(symbol)
                            .declarations
                            .clone()
                            .iter()
                            .any(|&d| !matches!(self.kind(d), k::SOURCE_FILE | k::MODULE_DECLARATION | k::ENUM_DECLARATION))
                    {
                        let t = self.get_type_of_symbol_at_location(symbol, node);
                        let mut t = self.remove_optional_type_marker(t);
                        if self.has_type_facts_undefined_or_null(t) != 0 && (right_of_dot || right_of_question_dot) {
                            t = self.get_non_nullable_type(t);
                        }
                        self.add_type_properties(finder, data, node, t, position, right_of_question_dot);
                    }
                    return;
                }
            }
        }
        if !type_location || self.is_part_of_type_query(node) {
            let t = self.get_type_of_node(node);
            let mut t = self.remove_optional_type_marker(t);
            if !type_location {
                if self.has_type_facts_undefined_or_null(t) != 0 && (right_of_dot || right_of_question_dot) {
                    t = self.get_non_nullable_type(t);
                }
                self.add_type_properties(finder, data, node, t, position, right_of_question_dot);
            } else {
                let t = self.get_non_nullable_type(t);
                self.add_type_properties(finder, data, node, t, position, right_of_question_dot);
            }
        }
    }

    fn add_type_properties(
        &mut self,
        finder: &mut Finder,
        data: &mut SymbolData,
        node: Node,
        t: TypeId,
        position: usize,
        right_of_question_dot: bool,
    ) {
        let string_index = self.intrinsics.string;
        if self.get_index_info_of_type(t, string_index).is_some() {
            data.new_identifier = true;
        }
        if right_of_question_dot && !self.get_signatures_of_type(t, false).is_empty() {
            data.new_identifier = true;
        }
        let access = if self.kind(node) == k::IMPORT_TYPE { node } else { self.parent(node) };
        let file = finder.file;
        if self.is_checked_file(file) {
            for symbol in self.augmented_properties_of_type_apparent(t) {
                if self.is_valid_property_access_for_completions(access, t, symbol) {
                    self.add_property_symbol(finder, data, symbol, position);
                }
            }
        } else {
            for symbol in self.properties_for_completion(t) {
                if self.is_valid_property_access_for_completions(access, t, symbol) {
                    data.symbols.push(symbol);
                }
            }
        }
    }

    fn add_property_symbol(&mut self, finder: &mut Finder, data: &mut SymbolData, symbol: SymbolId, position: usize) {
        let _ = position;
        let declarations = self.symbol(symbol).declarations.to_vec();
        let computed = declarations.iter().find_map(|&d| {
            let name = self.name_of_declaration(d);
            (name.is_some() && self.kind(name) == k::COMPUTED_PROPERTY_NAME).then_some(name)
        });
        if let Some(computed) = computed {
            let mut expression = self.expression(computed);
            while self.kind(expression) == k::PROPERTY_ACCESS_EXPRESSION {
                expression = self.expression(expression);
            }
            if self.kind(expression) != k::IDENTIFIER {
                return;
            }
            let name_symbol = self.get_symbol_at_location(expression);
            if name_symbol == 0 {
                return;
            }
            let context = data.context_token.map(|c| finder.written_node(c)).unwrap_or(Node::NONE);
            let Some(first) = self.first_symbol_in_chain(name_symbol, context) else { return };
            if !data.symbols.contains(&first) {
                let index = data.symbols.len();
                data.symbols.push(first);
                data.sort.insert(first, sort::GLOBALS_OR_KEYWORDS);
                let module = self.get_parent_of_symbol(first);
                let external = module != 0
                    && self.symbol(module).flags & sf::MODULE != 0
                    && self.atoms.get(self.symbol(module).name).first() == Some(&u16::from(b'"'));
                let exported = external && {
                    let name = self.symbol(first).name;
                    let exports = self.get_exports_of_module(module);
                    self.table_get(exports, name) == first
                };
                if !exported {
                    data.origins.insert(index, Origin::SymbolMember);
                }
            }
        } else {
            let value = self.symbol(symbol).value_declaration;
            if value.is_some() && self.modifier_flags(value) & 256 != 0 && self.is_class_like(self.parent(value)) {
                data.sort.insert(symbol, sort::LOCAL_DECLARATION_PRIORITY);
            }
            data.symbols.push(symbol);
        }
    }

    fn first_symbol_in_chain(&mut self, symbol: SymbolId, enclosing: Node) -> Option<SymbolId> {
        if let Some(chain) = self.accessible_symbol_chain(symbol, enclosing, u32::MAX) {
            return chain.first().copied();
        }
        let parent = self.get_parent_of_symbol(symbol);
        if parent == 0 {
            return None;
        }
        if self.symbol(parent).declarations.iter().any(|&d| self.kind(d) == k::SOURCE_FILE) {
            Some(symbol)
        } else {
            self.first_symbol_in_chain(parent, enclosing)
        }
    }

    // ---- global and other completion ------------------------------------------------------------

    /// `tryGetGlobalSymbols`: the first kind of completion that fits, or none when one fits but has
    /// nothing to offer.
    fn global_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, previous: Option<NodeId>, position: usize) -> Option<()> {
        let attempts = [
            Checker::type_argument_literal_symbols,
            Checker::object_like_symbols,
            Checker::import_export_clause_symbols,
            Checker::import_attribute_symbols,
            Checker::local_export_symbols,
            Checker::constructor_symbols,
            Checker::class_like_symbols,
            Checker::jsx_attribute_symbols,
        ];
        for attempt in attempts {
            match attempt(self, finder, data, position) {
                Outcome::Next => {}
                Outcome::Found => return Some(()),
                Outcome::Nothing => return None,
            }
        }
        self.everything_in_scope(finder, data, previous, position);
        Some(())
    }

    fn type_argument_literal_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, _position: usize) -> Outcome {
        let Some(token) = data.context_token else { return Outcome::Next };
        let parent = finder.parent(token);
        let literal = match finder.kind(token) {
            k::OPEN_BRACE_TOKEN => (finder.kind(parent) == k::TYPE_LITERAL).then_some(parent),
            k::SEMICOLON_TOKEN | k::COMMA_TOKEN | k::IDENTIFIER => (finder.kind(parent) == k::PROPERTY_SIGNATURE
                && finder.kind(finder.parent(parent)) == k::TYPE_LITERAL)
                .then(|| finder.parent(parent)),
            _ => None,
        };
        let Some(literal) = literal else { return Outcome::Next };
        let literal = finder.written_node(literal);
        let outer = self.parent(literal);
        let container = if self.kind(outer) == k::INTERSECTION_TYPE { outer } else { literal };
        let Some(expected) = self.constraint_of_type_argument_property(container) else { return Outcome::Next };
        let actual = self.get_type_from_type_node(container);
        let members = self.properties_for_completion(expected);
        let existing: HashSet<Atom> = self.properties_for_completion(actual).iter().map(|&s| self.symbol(s).name).collect();
        for member in members {
            if !existing.contains(&self.symbol(member).name) {
                data.symbols.push(member);
            }
        }
        data.kind = Kind::ObjectPropertyDeclaration;
        data.new_identifier = true;
        Outcome::Found
    }

    fn constraint_of_type_argument_property(&mut self, node: Node) -> Option<TypeId> {
        if node.is_none() {
            return None;
        }
        let parent = self.parent(node);
        if self.is_type_node_or_keyword(node) && matches!(self.kind(parent), k::TYPE_REFERENCE | k::EXPRESSION_WITH_TYPE_ARGUMENTS) {
            return self.type_argument_constraint(node);
        }
        let t = self.constraint_of_type_argument_property(parent)?;
        match self.kind(node) {
            k::PROPERTY_SIGNATURE => {
                let symbol = self.node_symbol(node);
                let name = self.symbol(symbol).name;
                self.get_type_of_property_of_contextual_type(t, name, None)
            }
            k::INTERSECTION_TYPE | k::TYPE_LITERAL | k::UNION_TYPE => Some(t),
            _ => None,
        }
    }

    fn is_type_node_or_keyword(&self, node: Node) -> bool {
        self.is_type_node_kind(node)
            || matches!(
                self.kind(node),
                k::ANY_KEYWORD
                    | k::UNKNOWN_KEYWORD
                    | k::NUMBER_KEYWORD
                    | k::BIG_INT_KEYWORD
                    | k::OBJECT_KEYWORD
                    | k::BOOLEAN_KEYWORD
                    | k::STRING_KEYWORD
                    | k::SYMBOL_KEYWORD
                    | k::VOID_KEYWORD
                    | k::UNDEFINED_KEYWORD
                    | k::NEVER_KEYWORD
                    | k::INTRINSIC_KEYWORD
                    | k::EXPRESSION_WITH_TYPE_ARGUMENTS
            )
    }

    fn object_like_container(&mut self, finder: &mut Finder, token: NodeId, position: usize) -> Option<NodeId> {
        let parent = finder.parent(token);
        let parent_kind = finder.kind(parent);
        let grandparent = finder.parent(parent);
        let object = |f: &Finder, n: NodeId| (f.kind(n) == k::OBJECT_LITERAL_EXPRESSION).then_some(n);
        match finder.kind(token) {
            k::OPEN_BRACE_TOKEN | k::COMMA_TOKEN => {
                matches!(parent_kind, k::OBJECT_LITERAL_EXPRESSION | k::OBJECT_BINDING_PATTERN).then_some(parent)
            }
            k::ASTERISK_TOKEN => (parent_kind == k::METHOD_DECLARATION).then(|| object(finder, grandparent)).flatten(),
            k::ASYNC_KEYWORD => object(finder, grandparent),
            k::IDENTIFIER => {
                let text = finder.written_node(token);
                if self.text_u16(text) == utf16("async").as_slice() && parent_kind == k::SHORTHAND_PROPERTY_ASSIGNMENT {
                    return Some(grandparent);
                }
                if finder.kind(grandparent) == k::OBJECT_LITERAL_EXPRESSION
                    && (parent_kind == k::SPREAD_ASSIGNMENT
                        || parent_kind == k::SHORTHAND_PROPERTY_ASSIGNMENT && !finder.same_line(finder.end(token), position))
                {
                    return Some(grandparent);
                }
                self.property_assignment_container(finder, token, parent)
            }
            kind => {
                let method = matches!(finder.kind(grandparent), k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR);
                let method = matches!(parent_kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) && false || method;
                if method && finder.kind(finder.parent(grandparent)) == k::OBJECT_LITERAL_EXPRESSION {
                    return Some(finder.parent(grandparent));
                }
                if parent_kind == k::SPREAD_ASSIGNMENT && finder.kind(grandparent) == k::OBJECT_LITERAL_EXPRESSION {
                    return Some(grandparent);
                }
                if kind == k::COLON_TOKEN {
                    return None;
                }
                self.property_assignment_container(finder, token, parent)
            }
        }
    }

    fn property_assignment_container(&mut self, finder: &mut Finder, token: NodeId, parent: NodeId) -> Option<NodeId> {
        let ancestor = finder.ancestor(parent, |f, n| Ok(f.kind(n) == k::PROPERTY_ASSIGNMENT))?;
        if finder.last_token(ancestor) != Some(token) {
            return None;
        }
        let object = finder.parent(ancestor);
        (finder.kind(object) == k::OBJECT_LITERAL_EXPRESSION).then_some(object)
    }

    fn object_like_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, position: usize) -> Outcome {
        let Some(token) = data.context_token else { return Outcome::Next };
        if finder.kind(token) == k::DOT_DOT_DOT_TOKEN {
            return Outcome::Next;
        }
        let Some(container) = self.object_like_container(finder, token, position) else { return Outcome::Next };
        let container = finder.written_node(container);
        data.kind = Kind::ObjectPropertyDeclaration;
        let members: Vec<SymbolId>;
        let existing: Vec<Node>;
        if self.kind(container) == k::OBJECT_LITERAL_EXPRESSION {
            let Some(instantiated) = self.object_literal_contextual_type(container) else {
                if self.tree(container).flags(container.id) & (1 << 26) != 0 {
                    return Outcome::Nothing;
                }
                return Outcome::Next;
            };
            let completions = self.contextual_type_for_service(container, 4);
            let relevant = completions.unwrap_or(instantiated);
            let string = self.intrinsics.string;
            let number = self.intrinsics.number;
            let has_string_index = self.get_index_info_of_type(relevant, string).is_some();
            let has_number_index = self.get_index_info_of_type(relevant, number).is_some();
            data.new_identifier = has_string_index || has_number_index;
            members = self.properties_for_object_expression(instantiated, completions, container);
            existing = self.elements(container, F::Properties);
            if members.is_empty() && !has_number_index {
                return Outcome::Next;
            }
        } else {
            data.new_identifier = false;
            let mut root = self.parent(container);
            while self.kind(root) == k::BINDING_ELEMENT {
                let pattern = self.parent(root);
                root = self.parent(pattern);
            }
            let variable_like = matches!(
                self.kind(root),
                k::BINDING_ELEMENT
                    | k::ENUM_MEMBER
                    | k::PARAMETER
                    | k::PROPERTY_ASSIGNMENT
                    | k::PROPERTY_DECLARATION
                    | k::PROPERTY_SIGNATURE
                    | k::SHORTHAND_PROPERTY_ASSIGNMENT
                    | k::VARIABLE_DECLARATION
            );
            if !variable_like {
                return Outcome::Next;
            }
            let root_parent = self.parent(root);
            let for_of = {
                let outer = self.parent(root_parent);
                self.kind(outer) == k::FOR_OF_STATEMENT
            };
            let mut can_get_type = self.initializer(root).is_some() || self.get_effective_type_annotation_node(root).is_some() || for_of;
            if !can_get_type && self.kind(root) == k::PARAMETER {
                if u::is_expression(self.tree(root_parent), root_parent.id) {
                    can_get_type = self.contextual_type_for_service(root_parent, 0).is_some();
                } else if matches!(self.kind(root_parent), k::METHOD_DECLARATION | k::SET_ACCESSOR) {
                    let outer = self.parent(root_parent);
                    can_get_type = u::is_expression(self.tree(outer), outer.id) && self.contextual_type_for_service(outer, 0).is_some();
                }
            }
            if !can_get_type {
                return Outcome::Found;
            }
            let t = self.get_type_of_node(container);
            let properties = self.get_properties_of_type(t).to_vec();
            members = properties.into_iter().filter(|&p| self.is_property_accessible(container, false, false, t, p)).collect();
            existing = self.elements(container, F::Elements);
        }
        if !members.is_empty() {
            let filtered = self.filter_object_members(finder, data, members, &existing, position);
            data.symbols.extend(filtered);
            self.set_sort_to_optional(data);
        }
        Outcome::Found
    }

    fn object_literal_contextual_type(&mut self, node: Node) -> Option<TypeId> {
        if let Some(t) = self.contextual_type_for_service(node, 0) {
            return Some(t);
        }
        let mut parent = self.parent(node);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            parent = self.parent(parent);
        }
        if self.kind(parent) == k::BINARY_EXPRESSION {
            let operator = self.child(parent, F::OperatorToken);
            if self.kind(operator) == k::EQUALS_TOKEN && self.child(parent, F::Left) == node {
                return Some(self.get_type_of_node(parent));
            }
        }
        if u::is_expression(self.tree(parent), parent.id) {
            return self.contextual_type_for_service(parent, 0);
        }
        None
    }

    pub(crate) fn properties_for_object_expression(&mut self, contextual: TypeId, completions: Option<TypeId>, object: Node) -> Vec<SymbolId> {
        let has_completions = completions.is_some_and(|c| c != contextual);
        let types = if self.flags(contextual) & tf::UNION != 0 { self.types_of(contextual).to_vec() } else { vec![contextual] };
        let mut kept = Vec::new();
        for t in types {
            if self.get_promised_type_of_promise(t, Node::NONE).is_none() {
                kept.push(t);
            }
        }
        let filtered = self.get_union_type(&kept);
        let t = match completions {
            Some(completions) if has_completions && self.flags(completions) & tf::ANY_OR_UNKNOWN == 0 => {
                self.get_union_type(&[filtered, completions])
            }
            _ => filtered,
        };
        let properties = self.apparent_properties_for_object(t, object);
        if self.is_class_type(t) && self.contains_non_public(&properties) {
            return Vec::new();
        }
        if has_completions {
            properties
                .into_iter()
                .filter(|&p| {
                    let declarations = self.symbol(p).declarations.clone();
                    declarations.is_empty() || declarations.iter().any(|&d| self.parent(d) != object)
                })
                .collect()
        } else {
            properties
        }
    }

    fn apparent_properties_for_object(&mut self, t: TypeId, node: Node) -> Vec<SymbolId> {
        if self.flags(t) & tf::UNION == 0 {
            return self.augmented_properties_of_type_apparent(t);
        }
        let mut members = Vec::new();
        for member in self.types_of(t).to_vec() {
            if self.flags(member) & tf::PRIMITIVE != 0
                || self.is_array_like_type(member)
                || self.is_type_invalid_due_to_union_discriminant(member, node)
                || !self.get_signatures_of_type(member, false).is_empty()
                || !self.get_signatures_of_type(member, true).is_empty()
            {
                continue;
            }
            if self.is_class_type(member) {
                let properties = self.augmented_properties_of_type_apparent(member);
                if self.contains_non_public(&properties) {
                    continue;
                }
            }
            members.push(member);
        }
        self.all_possible_properties_of_types(&members)
    }

    fn is_class_type(&mut self, t: TypeId) -> bool {
        self.object_flags(t) & crate::generated::flags::object_flags::CLASS != 0
    }

    fn contains_non_public(&mut self, properties: &[SymbolId]) -> bool {
        properties.iter().any(|&p| self.get_declaration_modifier_flags_from_symbol(p, false) & 6 != 0)
    }

    fn filter_object_members(
        &mut self,
        finder: &mut Finder,
        data: &mut SymbolData,
        members: Vec<SymbolId>,
        existing: &[Node],
        position: usize,
    ) -> Vec<SymbolId> {
        if existing.is_empty() {
            return members;
        }
        let mut spread = HashSet::default();
        let mut names = HashSet::default();
        for &member in existing {
            if !matches!(
                self.kind(member),
                k::PROPERTY_ASSIGNMENT
                    | k::SHORTHAND_PROPERTY_ASSIGNMENT
                    | k::BINDING_ELEMENT
                    | k::METHOD_DECLARATION
                    | k::GET_ACCESSOR
                    | k::SET_ACCESSOR
                    | k::SPREAD_ASSIGNMENT
            ) || finder.is_editing(member.id, position)
            {
                continue;
            }
            let mut name = None;
            if self.kind(member) == k::SPREAD_ASSIGNMENT {
                self.spread_members(member, &mut spread);
            } else if self.kind(member) == k::BINDING_ELEMENT && self.child(member, F::PropertyName).is_some() {
                let property = self.child(member, F::PropertyName);
                if self.kind(property) == k::IDENTIFIER {
                    name = Some(self.text(property));
                }
            } else {
                let declared = self.name_of_declaration(member);
                if declared.is_some()
                    && matches!(
                        self.kind(declared),
                        k::IDENTIFIER | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL
                    )
                {
                    let text = self.text_u16(declared).to_vec();
                    name = Some(self.atoms.intern(&text));
                }
            }
            if let Some(name) = name {
                names.insert(name);
            }
        }
        let filtered: Vec<SymbolId> = members.into_iter().filter(|&m| !names.contains(&self.symbol(m).name)).collect();
        self.sort_spread_members(data, &spread, &filtered);
        filtered
    }

    fn spread_members(&mut self, spread: Node, members: &mut HashSet<Atom>) {
        let expression = self.expression(spread);
        let symbol = self.get_symbol_at_location(expression);
        if symbol == 0 {
            return;
        }
        let t = self.get_type_of_symbol_at_location(symbol, expression);
        if self.flags(t) & tf::OBJECT == 0 {
            return;
        }
        for property in self.get_properties_of_type(t).to_vec() {
            members.insert(self.symbol(property).name);
        }
    }

    fn sort_spread_members(&mut self, data: &mut SymbolData, spread: &HashSet<Atom>, members: &[SymbolId]) {
        if spread.is_empty() {
            return;
        }
        for &member in members {
            if spread.contains(&self.symbol(member).name) {
                data.sort.insert(member, sort::MEMBER_DECLARED_BY_SPREAD_ASSIGNMENT);
            }
        }
    }

    fn set_sort_to_optional(&mut self, data: &mut SymbolData) {
        for &symbol in &data.symbols {
            if self.symbol(symbol).flags & sf::OPTIONAL != 0 {
                data.sort.entry(symbol).or_insert(sort::OPTIONAL_MEMBER);
            }
        }
    }

    fn import_export_clause_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, position: usize) -> Outcome {
        let Some(token) = data.context_token else { return Outcome::Next };
        let parent = finder.parent(token);
        let type_keyword_or_identifier = finder.kind(token) == k::TYPE_KEYWORD
            || finder.kind(token) == k::IDENTIFIER && finder.text[finder.start(token)..finder.end(token)] == utf16("type")[..];
        let named = |f: &Finder, n: NodeId| matches!(f.kind(n), k::NAMED_IMPORTS | k::NAMED_EXPORTS).then_some(n);
        let clause = if matches!(finder.kind(token), k::OPEN_BRACE_TOKEN | k::COMMA_TOKEN) {
            named(finder, parent)
        } else if type_keyword_or_identifier {
            named(finder, finder.parent(parent))
        } else {
            None
        };
        let Some(clause) = clause else { return Outcome::Next };
        if !type_keyword_or_identifier {
            data.keywords = Keywords::TypeKeyword;
        }
        let exports = finder.kind(clause) == k::NAMED_EXPORTS;
        let clause = finder.written_node(clause);
        let mut declaration = self.parent(clause);
        if !exports {
            declaration = self.parent(declaration);
        }
        let specifier = self.child(declaration, F::ModuleSpecifier);
        if specifier.is_none() {
            data.new_identifier = true;
            return if exports { Outcome::Next } else { Outcome::Nothing };
        }
        let module = self.get_symbol_at_location(specifier);
        if module == 0 {
            data.new_identifier = true;
            return Outcome::Nothing;
        }
        data.kind = Kind::MemberLike;
        data.new_identifier = false;
        let all = self.exports_and_properties_of_module(module);
        let mut existing = HashSet::default();
        for element in self.elements(clause, F::Elements) {
            if finder.is_editing(element.id, position) {
                continue;
            }
            let mut name = self.child(element, F::PropertyName);
            if name.is_none() {
                name = self.name(element);
            }
            let text = self.text_u16(name).to_vec();
            existing.insert(self.atoms.intern(&text));
        }
        let default = self.atoms.intern(&utf16("default"));
        let uniques: Vec<SymbolId> = all
            .into_iter()
            .filter(|&s| self.symbol(s).name != default && !existing.contains(&self.symbol(s).name))
            .collect();
        if uniques.is_empty() {
            data.keywords = Keywords::None;
        }
        data.symbols.extend(uniques);
        Outcome::Found
    }

    pub(crate) fn exports_and_properties_of_module(&mut self, module: SymbolId) -> Vec<SymbolId> {
        let exports = self.get_exports_of_module(module);
        let mut all: Vec<SymbolId> = self
            .table_symbols(exports)
            .into_iter()
            .filter(|&s| !self.is_reserved_member_name(self.symbol(s).name))
            .collect();
        let resolved = self.resolve_external_module_symbol(module, false);
        if resolved != module {
            let t = self.get_type_of_symbol(resolved);
            if self.should_treat_properties_as_exports(t) {
                all.extend(self.get_properties_of_type(t).to_vec());
            }
        }
        all
    }

    fn should_treat_properties_as_exports(&mut self, t: TypeId) -> bool {
        !(self.flags(t) & tf::PRIMITIVE != 0
            || self.object_flags(t) & crate::generated::flags::object_flags::CLASS != 0
            || self.is_array_type(t)
            || self.is_tuple_type(t))
    }

    fn import_attribute_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, _position: usize) -> Outcome {
        let Some(token) = data.context_token else { return Outcome::Next };
        let parent = finder.parent(token);
        let attributes = match finder.kind(token) {
            k::OPEN_BRACE_TOKEN | k::COMMA_TOKEN => (finder.kind(parent) == k::IMPORT_ATTRIBUTES).then_some(parent),
            k::COLON_TOKEN => (finder.kind(finder.parent(parent)) == k::IMPORT_ATTRIBUTES).then(|| finder.parent(parent)),
            _ => None,
        };
        let Some(attributes) = attributes else { return Outcome::Next };
        let attributes = finder.written_node(attributes);
        let mut existing = HashSet::default();
        for element in self.elements(attributes, F::Elements) {
            let name = self.name(element);
            let text = self.text_u16(name).to_vec();
            existing.insert(self.atoms.intern(&text));
        }
        let t = self.get_type_of_node(attributes);
        data.symbols = self
            .augmented_properties_of_type_apparent(t)
            .into_iter()
            .filter(|&s| !existing.contains(&self.symbol(s).name))
            .collect();
        Outcome::Found
    }

    fn local_export_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, _position: usize) -> Outcome {
        let Some(token) = data.context_token else { return Outcome::Next };
        let parent = finder.parent(token);
        if !matches!(finder.kind(token), k::OPEN_BRACE_TOKEN | k::COMMA_TOKEN) || finder.kind(parent) != k::NAMED_EXPORTS {
            return Outcome::Next;
        }
        let mut container = finder.written_node(parent);
        while !matches!(self.kind(container), k::SOURCE_FILE | k::MODULE_DECLARATION) {
            container = self.parent(container);
        }
        data.kind = Kind::None;
        data.new_identifier = false;
        let locals = self.node_locals(container);
        let symbol = self.node_symbol(container);
        let entries: Vec<(Atom, SymbolId)> = self.tables[locals as usize].entries.iter().map(|(&n, &s)| (n, s)).collect();
        for (name, local) in entries {
            data.symbols.push(local);
            if symbol != 0 {
                let exports = self.symbol(symbol).exports;
                if self.table_get(exports, name) != 0 {
                    data.sort.insert(local, sort::OPTIONAL_MEMBER);
                }
            }
        }
        Outcome::Found
    }

    fn is_constructor_parameter_completion(&self, finder: &Finder, node: NodeId) -> bool {
        let parent = finder.parent(node);
        finder.kind(parent) == k::PARAMETER
            && finder.kind(finder.parent(parent)) == k::CONSTRUCTOR
            && (is_parameter_property_modifier(finder.kind(node)) || self.is_declaration_name_token(finder, node))
    }

    fn constructor_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, _position: usize) -> Outcome {
        let Some(token) = data.context_token else { return Outcome::Next };
        let parent = finder.parent(token);
        let found = match finder.kind(token) {
            k::OPEN_PAREN_TOKEN | k::COMMA_TOKEN => finder.kind(parent) == k::CONSTRUCTOR,
            _ => self.is_constructor_parameter_completion(finder, token),
        };
        if !found {
            return Outcome::Next;
        }
        data.kind = Kind::None;
        data.new_identifier = true;
        data.keywords = Keywords::ConstructorParameter;
        Outcome::Found
    }

    fn is_from_object_type_declaration(&self, finder: &Finder, node: NodeId) -> bool {
        let parent = finder.parent(node);
        (u::is_class_element_kind(finder.kind(parent)) || is_type_element(finder.kind(parent)))
            && is_object_type_declaration(finder.kind(finder.parent(parent)))
    }

    fn keyword_for_token(&mut self, finder: &Finder, token: NodeId) -> u16 {
        let kind = finder.kind(token);
        if kind == k::IDENTIFIER {
            let node = finder.written_node(token);
            string_to_token(self.text_u16(node)).unwrap_or(0)
        } else {
            kind
        }
    }

    fn object_type_declaration_container(&mut self, finder: &mut Finder, context: Option<NodeId>, location: NodeId, position: usize) -> Option<NodeId> {
        let location_kind = finder.kind(location);
        let location_parent = finder.parent(location);
        let object = |f: &Finder, n: NodeId| is_object_type_declaration(f.kind(n)).then_some(n);
        match location_kind {
            k::SYNTAX_LIST => return object(finder, location_parent),
            k::END_OF_FILE_TOKEN => {
                let statements = finder.tree.elements(finder.tree.root, F::Statements);
                let last = statements.last().copied();
                if let Some(last) = last.and_then(|l| object(finder, l)) {
                    if !finder.has_child(last, k::CLOSE_BRACE_TOKEN) {
                        return Some(last);
                    }
                }
            }
            k::PRIVATE_IDENTIFIER => {
                if finder.kind(location_parent) == k::PROPERTY_DECLARATION {
                    return finder.ancestor(location, |f, n| Ok(matches!(f.kind(n), k::CLASS_DECLARATION | k::CLASS_EXPRESSION)));
                }
            }
            k::IDENTIFIER => {
                let node = finder.written_node(location);
                if string_to_token(self.text_u16(node)).is_some_and(ferroedit_ts_syntax::scanner::is_keyword) {
                    return None;
                }
                if finder.kind(location_parent) == k::PROPERTY_DECLARATION && finder.tree.child(location_parent, F::Initializer) == location {
                    return None;
                }
                if self.is_from_object_type_declaration(finder, location) {
                    return finder.ancestor(location, |f, n| Ok(is_object_type_declaration(f.kind(n))));
                }
            }
            _ => {}
        }
        let context = context?;
        let context_parent = finder.parent(context);
        if location_kind == k::CONSTRUCTOR_KEYWORD
            || finder.kind(context) == k::IDENTIFIER
                && finder.kind(context_parent) == k::PROPERTY_DECLARATION
                && matches!(location_kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION)
        {
            return finder.ancestor(context, |f, n| Ok(matches!(f.kind(n), k::CLASS_DECLARATION | k::CLASS_EXPRESSION)));
        }
        match finder.kind(context) {
            k::EQUALS_TOKEN => None,
            k::SEMICOLON_TOKEN | k::CLOSE_BRACE_TOKEN => {
                if self.is_from_object_type_declaration(finder, location)
                    && finder.tree.child(location_parent, F::Name) == location
                {
                    Some(finder.parent(location_parent))
                } else {
                    object(finder, location)
                }
            }
            k::OPEN_BRACE_TOKEN | k::COMMA_TOKEN => object(finder, context_parent),
            _ => {
                if object(finder, location).is_some() {
                    if !finder.same_line(finder.end(context), position) {
                        return Some(location);
                    }
                    let grandparent = finder.parent(context_parent);
                    let class = matches!(finder.kind(grandparent), k::CLASS_DECLARATION | k::CLASS_EXPRESSION);
                    let valid = move |kind: u16| if class { is_class_member_completion_keyword(kind) } else { kind == k::READONLY_KEYWORD };
                    let keyword = finder.kind(context);
                    let identifier = if keyword == k::IDENTIFIER { self.keyword_for_token(finder, context) } else { 0 };
                    if valid(keyword) || keyword == k::ASTERISK_TOKEN || keyword == k::IDENTIFIER && valid(identifier) {
                        return Some(grandparent);
                    }
                }
                None
            }
        }
    }

    fn class_like_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, position: usize) -> Outcome {
        let context = data.context_token;
        let Some(declaration) = self.object_type_declaration_container(finder, context, data.location, position) else {
            return Outcome::Next;
        };
        data.kind = Kind::MemberLike;
        data.new_identifier = true;
        let class = matches!(finder.kind(declaration), k::CLASS_DECLARATION | k::CLASS_EXPRESSION);
        data.keywords = match context.map(|c| finder.kind(c)) {
            Some(k::ASTERISK_TOKEN) => Keywords::None,
            _ if class => Keywords::ClassElement,
            _ => Keywords::InterfaceElement,
        };
        if !class {
            return Outcome::Found;
        }
        let Some(context) = context else { return Outcome::Found };
        let class_element = if finder.kind(context) == k::SEMICOLON_TOKEN {
            finder.parent(finder.parent(context))
        } else {
            finder.parent(context)
        };
        let element = finder.written_node(class_element);
        let mut modifiers = if u::is_class_element_kind(self.kind(element)) { self.modifier_flags(element) } else { 0 };
        if finder.kind(context) == k::IDENTIFIER && !finder.is_editing(context, position) {
            let token = finder.written_node(context);
            let text = String::from_utf16_lossy(self.text_u16(token));
            modifiers |= match text.as_str() {
                "private" => 2,
                "static" => 256,
                "override" => 16,
                _ => 0,
            };
        }
        if self.kind(element) == k::CLASS_STATIC_BLOCK_DECLARATION {
            modifiers |= 256;
        }
        if modifiers & 2 == 0 {
            let declaration = finder.written_node(declaration);
            let bases: Vec<Node> = if modifiers & 16 != 0 {
                let base = self.get_effective_base_type_node(declaration);
                if base.is_some() { vec![base] } else { Vec::new() }
            } else {
                self.all_super_type_nodes(declaration)
            };
            let mut base_symbols = Vec::new();
            for base in bases {
                let t = self.get_type_of_node(base);
                if modifiers & 256 != 0 {
                    let symbol = self.ty(t).symbol;
                    if symbol != 0 {
                        let static_type = self.get_type_of_symbol_at_location(symbol, declaration);
                        base_symbols.extend(self.get_properties_of_type(static_type).to_vec());
                    }
                } else {
                    base_symbols.extend(self.get_properties_of_type(t).to_vec());
                }
            }
            let members = self.elements(declaration, F::Members);
            let filtered = self.filter_class_members(finder, base_symbols, &members, modifiers, position);
            data.symbols.extend(filtered);
            for (i, &symbol) in data.symbols.clone().iter().enumerate() {
                let value = self.symbol(symbol).value_declaration;
                if value.is_some() && u::is_class_element_kind(self.kind(value)) {
                    let name = self.name(value);
                    if name.is_some() && self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                        let written = self.symbol_to_string(symbol);
                        data.origins.insert(i, Origin::Computed(written));
                    }
                }
            }
        }
        Outcome::Found
    }

    pub(crate) fn all_super_type_nodes(&mut self, declaration: Node) -> Vec<Node> {
        let mut nodes = Vec::new();
        if self.kind(declaration) == k::INTERFACE_DECLARATION {
            for clause in self.elements(declaration, F::HeritageClauses) {
                if self.tree(clause).node(clause.id).aux == u32::from(k::EXTENDS_KEYWORD) {
                    nodes.extend(self.elements(clause, F::Types));
                }
            }
            return nodes;
        }
        let base = self.get_effective_base_type_node(declaration);
        if base.is_some() {
            nodes.push(base);
        }
        for clause in self.elements(declaration, F::HeritageClauses) {
            if self.tree(clause).node(clause.id).aux == u32::from(k::IMPLEMENTS_KEYWORD) {
                nodes.extend(self.elements(clause, F::Types));
            }
        }
        nodes
    }

    fn filter_class_members(
        &mut self,
        finder: &mut Finder,
        base_symbols: Vec<SymbolId>,
        members: &[Node],
        modifiers: u32,
        position: usize,
    ) -> Vec<SymbolId> {
        let mut existing = HashSet::default();
        for &member in members {
            if !matches!(self.kind(member), k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
                || finder.is_editing(member.id, position)
                || self.modifier_flags(member) & 2 != 0
                || u::is_static(self.tree(member), member.id) != (modifiers & 256 != 0)
            {
                continue;
            }
            let name = self.name(member);
            if name.is_some() {
                if let Some(text) = self.property_name_text(name) {
                    existing.insert(self.atoms.intern(&text));
                } else if self.kind(name) == k::PRIVATE_IDENTIFIER {
                    let text = self.text_u16(name).to_vec();
                    existing.insert(self.atoms.intern(&text));
                }
            }
        }
        base_symbols
            .into_iter()
            .filter(|&property| {
                let value = self.symbol(property).value_declaration;
                !existing.contains(&self.symbol(property).name)
                    && !self.symbol(property).declarations.is_empty()
                    && self.get_declaration_modifier_flags_from_symbol(property, false) & 2 == 0
                    && !(value.is_some() && self.is_private_identifier_class_element_declaration(value))
            })
            .collect()
    }

    fn jsx_container(&mut self, finder: &mut Finder, context: NodeId) -> Option<NodeId> {
        let parent = finder.parent(context);
        let parent_kind = finder.kind(parent);
        match finder.kind(context) {
            k::GREATER_THAN_TOKEN
            | k::LESS_THAN_SLASH_TOKEN
            | k::SLASH_TOKEN
            | k::IDENTIFIER
            | k::PROPERTY_ACCESS_EXPRESSION
            | k::JSX_ATTRIBUTES
            | k::JSX_ATTRIBUTE
            | k::JSX_SPREAD_ATTRIBUTE => {
                if matches!(parent_kind, k::JSX_SELF_CLOSING_ELEMENT | k::JSX_OPENING_ELEMENT) {
                    if finder.kind(context) == k::GREATER_THAN_TOKEN {
                        let preceding = finder.before(context);
                        let written = finder.written_node(parent);
                        let has_type_arguments = self.has_list(written, F::TypeArguments);
                        if !has_type_arguments || preceding.is_some_and(|p| finder.kind(p) == k::SLASH_TOKEN) {
                            return None;
                        }
                    }
                    Some(parent)
                } else if parent_kind == k::JSX_ATTRIBUTE {
                    Some(finder.parent(finder.parent(parent)))
                } else {
                    None
                }
            }
            k::STRING_LITERAL => matches!(parent_kind, k::JSX_ATTRIBUTE | k::JSX_SPREAD_ATTRIBUTE).then(|| finder.parent(finder.parent(parent))),
            k::CLOSE_BRACE_TOKEN => {
                if parent_kind == k::JSX_EXPRESSION && finder.kind(finder.parent(parent)) == k::JSX_ATTRIBUTE {
                    Some(finder.parent(finder.parent(finder.parent(parent))))
                } else if parent_kind == k::JSX_SPREAD_ATTRIBUTE {
                    Some(finder.parent(finder.parent(parent)))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn jsx_attribute_symbols(&mut self, finder: &mut Finder, data: &mut SymbolData, position: usize) -> Outcome {
        let Some(context) = data.context_token else { return Outcome::Next };
        let Some(container) = self.jsx_container(finder, context) else { return Outcome::Next };
        let container = finder.written_node(container);
        let attributes = self.child(container, F::Attributes);
        let Some(attributes_type) = self.contextual_type_for_service(attributes, 0) else { return Outcome::Next };
        let completions = self.contextual_type_for_service(attributes, 4);
        let properties = self.properties_for_object_expression(attributes_type, completions, attributes);
        let written = self.elements(attributes, F::Properties);
        let mut seen = HashSet::default();
        let mut spread = HashSet::default();
        for attribute in written {
            if finder.is_editing(attribute.id, position) {
                continue;
            }
            if self.kind(attribute) == k::JSX_ATTRIBUTE {
                let name = self.name(attribute);
                let text = self.jsx_attribute_name_text(name);
                seen.insert(self.atoms.intern(&text));
            } else if self.kind(attribute) == k::JSX_SPREAD_ATTRIBUTE {
                self.spread_members(attribute, &mut spread);
            }
        }
        let filtered: Vec<SymbolId> = properties.into_iter().filter(|&p| !seen.contains(&self.symbol(p).name)).collect();
        self.sort_spread_members(data, &spread, &filtered);
        data.symbols.extend(filtered);
        self.set_sort_to_optional(data);
        data.kind = Kind::MemberLike;
        data.new_identifier = false;
        Outcome::Found
    }

    pub(crate) fn jsx_attribute_name_text(&mut self, name: Node) -> Vec<u16> {
        if self.kind(name) == k::JSX_NAMESPACED_NAME {
            let namespace = self.child(name, F::Namespace);
            let local = self.name(name);
            let mut text = self.text_u16(namespace).to_vec();
            text.push(u16::from(b':'));
            text.extend_from_slice(self.text_u16(local));
            text
        } else {
            self.text_u16(name).to_vec()
        }
    }

    fn everything_in_scope(&mut self, finder: &mut Finder, data: &mut SymbolData, previous: Option<NodeId>, position: usize) {
        let context = data.context_token;
        let function_body = context.is_some_and(|c| {
            let parent = finder.parent(c);
            // No previous node equals a function's missing body.
            let mut previous_node = 0;
            let mut current = parent;
            loop {
                let kind = finder.kind(current);
                if matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
                    return false;
                }
                if u::is_function_like_declaration_kind(kind) && previous_node == finder.tree.child(current, F::Body) {
                    return true;
                }
                previous_node = current;
                if current == finder.tree.root {
                    return false;
                }
                current = finder.parent(current);
            }
        });
        data.keywords = if function_body { Keywords::FunctionLikeBody } else { Keywords::All };
        data.kind = Kind::Global;
        data.new_identifier = context.is_some_and(|c| self.is_new_identifier_after(finder, c, position));
        let adjusted = match previous {
            Some(p) if Some(p) != context => finder.start(p),
            _ => position,
        };
        let mut scope = context;
        while let Some(node) = scope {
            if finder.cst.position_belongs(node, adjusted) {
                break;
            }
            scope = (node != finder.tree.root).then(|| finder.parent(node));
        }
        let scope_node = finder.written_node(scope.unwrap_or(finder.tree.root));
        let mut meanings = sf::TYPE | sf::NAMESPACE | sf::ALIAS;
        if !data.type_only {
            meanings |= sf::VALUE;
        }
        let promotes = previous.is_some_and(|p| {
            // Punctuation and most keywords are never expressions, so nothing need be promoted
            // after them.
            let kind = finder.kind(p);
            let word = ferroedit_ts_syntax::scanner::is_keyword(kind)
                && !matches!(kind, k::THIS_KEYWORD | k::SUPER_KEYWORD | k::NULL_KEYWORD | k::TRUE_KEYWORD | k::FALSE_KEYWORD);
            if word || (k::OPEN_BRACE_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&kind) {
                return false;
            }
            let node = finder.written_node(p);
            !self.is_valid_type_only_alias_use_site(node)
        });
        let found = self.symbols_in_scope(scope_node, meanings);
        data.symbols.extend(found);
        let file = finder.file;
        for i in 0..data.symbols.len() {
            let symbol = data.symbols[i];
            if symbol != self.arguments_symbol && !self.symbol(symbol).declarations.iter().any(|d| d.file == file) {
                data.sort.insert(symbol, sort::GLOBALS_OR_KEYWORDS);
            }
            if promotes && self.symbol(symbol).flags & sf::VALUE == 0 {
                let declarations = self.symbol(symbol).declarations.to_vec();
                if declarations.into_iter().any(|d| self.is_type_only_import_declaration_node(d)) {
                    data.origins.insert(i, Origin::TypeOnlyAlias);
                }
            }
        }
        if data.type_only {
            data.keywords = match context {
                Some(c) if matches!(finder.kind(finder.parent(c)), k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) => {
                    Keywords::TypeAssertion
                }
                _ => Keywords::Type,
            };
        }
    }

    fn is_type_only_import_declaration_node(&mut self, node: Node) -> bool {
        let phase = |c: &Checker, n: Node| c.tree(n).node(n.id).aux == u32::from(k::TYPE_KEYWORD);
        match self.kind(node) {
            k::IMPORT_SPECIFIER => {
                let clause = {
                    let bindings = self.parent(node);
                    self.parent(bindings)
                };
                self.is_type_only_import_or_export_declaration(node) || phase(self, clause)
            }
            k::NAMESPACE_IMPORT => {
                let clause = self.parent(node);
                phase(self, clause)
            }
            k::IMPORT_CLAUSE => phase(self, node),
            k::IMPORT_EQUALS_DECLARATION => self.is_type_only_import_or_export_declaration(node),
            _ => false,
        }
    }

    /// Whether what is typed after the token could be a new name.
    fn is_new_identifier_after(&mut self, finder: &mut Finder, context: NodeId, position: usize) -> bool {
        let parent = finder.parent(context);
        let containing = finder.kind(parent);
        let keyword = self.keyword_for_token(finder, context);
        match keyword {
            k::COMMA_TOKEN => matches!(
                containing,
                k::CALL_EXPRESSION
                    | k::NEW_EXPRESSION
                    | k::BINARY_EXPRESSION
                    | k::CONSTRUCTOR
                    | k::FUNCTION_TYPE
                    | k::OBJECT_LITERAL_EXPRESSION
                    | k::ARRAY_LITERAL_EXPRESSION
            ),
            k::OPEN_PAREN_TOKEN => matches!(
                containing,
                k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::PARENTHESIZED_EXPRESSION | k::CONSTRUCTOR | k::PARENTHESIZED_TYPE
            ),
            k::OPEN_BRACKET_TOKEN => matches!(
                containing,
                k::ARRAY_LITERAL_EXPRESSION | k::INDEX_SIGNATURE | k::TUPLE_TYPE | k::COMPUTED_PROPERTY_NAME
            ),
            k::MODULE_KEYWORD | k::NAMESPACE_KEYWORD | k::IMPORT_KEYWORD => true,
            k::DOT_TOKEN => containing == k::MODULE_DECLARATION,
            k::OPEN_BRACE_TOKEN => matches!(containing, k::CLASS_DECLARATION | k::OBJECT_LITERAL_EXPRESSION),
            k::EQUALS_TOKEN => matches!(containing, k::VARIABLE_DECLARATION | k::BINARY_EXPRESSION),
            k::TEMPLATE_HEAD => containing == k::TEMPLATE_EXPRESSION,
            k::TEMPLATE_MIDDLE => containing == k::TEMPLATE_SPAN,
            k::ASYNC_KEYWORD => matches!(containing, k::METHOD_DECLARATION | k::SHORTHAND_PROPERTY_ASSIGNMENT),
            k::ASTERISK_TOKEN => containing == k::METHOD_DECLARATION,
            _ => {
                let _ = position;
                is_class_member_completion_keyword(keyword)
            }
        }
    }

    // ---- blockers ------------------------------------------------------------------------------

    fn is_completion_list_blocker(
        &mut self,
        finder: &mut Finder,
        token: NodeId,
        location: NodeId,
        previous: Option<NodeId>,
        position: usize,
    ) -> bool {
        let kind = finder.kind(token);
        // In a string, regular expression or template.
        let regex = kind == k::REGULAR_EXPRESSION_LITERAL;
        let stringy = kind == k::STRING_LITERAL
            || matches!(kind, k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE | k::TEMPLATE_TAIL);
        if (regex || stringy)
            && (finder.contains_exclusive(token, position)
                || position == finder.end(token) && (finder.unterminated(token) || regex))
        {
            return true;
        }
        if self.is_solely_definition_location(finder, token, previous, position) {
            return true;
        }
        if kind == k::NUMERIC_LITERAL && finder.text.get(finder.end(token).wrapping_sub(1)) == Some(&u16::from(b'.')) {
            return true;
        }
        // In the text of JSX.
        if kind == k::JSX_TEXT {
            return true;
        }
        if kind == k::GREATER_THAN_TOKEN {
            let parent = finder.parent(token);
            let parent_kind = finder.kind(parent);
            if location == parent && matches!(finder.kind(location), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT) {
                return false;
            }
            if parent_kind == k::JSX_OPENING_ELEMENT {
                return finder.kind(finder.parent(location)) != k::JSX_OPENING_ELEMENT;
            }
            if matches!(parent_kind, k::JSX_CLOSING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT) {
                return finder.kind(finder.parent(parent)) == k::JSX_ELEMENT;
            }
        }
        kind == k::BIG_INT_LITERAL
    }

    fn is_solely_definition_location(&mut self, finder: &mut Finder, token: NodeId, previous: Option<NodeId>, position: usize) -> bool {
        let parent = finder.parent(token);
        let containing = finder.kind(parent);
        let grandparent = finder.parent(parent);
        let kind = finder.kind(token);
        let function_like = |k_: u16| u::is_function_like_kind(k_);
        let answer = match kind {
            k::COMMA_TOKEN => Some(
                containing == k::VARIABLE_DECLARATION
                    || containing == k::VARIABLE_DECLARATION_LIST && !self.is_possibly_type_argument_position(finder, token)
                    || containing == k::VARIABLE_STATEMENT
                    || containing == k::ENUM_DECLARATION
                    || function_like(containing) && containing != k::CONSTRUCTOR
                    || containing == k::INTERFACE_DECLARATION
                    || containing == k::ARRAY_BINDING_PATTERN
                    || containing == k::TYPE_ALIAS_DECLARATION
                    || matches!(containing, k::CLASS_DECLARATION | k::CLASS_EXPRESSION)
                        && self
                            .list_info(finder.written_node(parent), F::TypeParameters)
                            .is_some_and(|(_, end, _)| end >= finder.pos(token)),
            ),
            k::DOT_TOKEN => Some(containing == k::ARRAY_BINDING_PATTERN),
            k::COLON_TOKEN => Some(containing == k::BINDING_ELEMENT),
            k::OPEN_BRACKET_TOKEN => Some(containing == k::ARRAY_BINDING_PATTERN),
            k::OPEN_PAREN_TOKEN => Some(containing == k::CATCH_CLAUSE || function_like(containing) && containing != k::CONSTRUCTOR),
            k::OPEN_BRACE_TOKEN => Some(containing == k::ENUM_DECLARATION),
            k::LESS_THAN_TOKEN => Some(
                matches!(containing, k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION)
                    || function_like(containing),
            ),
            k::STATIC_KEYWORD => Some(
                containing == k::PROPERTY_DECLARATION && !matches!(finder.kind(grandparent), k::CLASS_DECLARATION | k::CLASS_EXPRESSION),
            ),
            k::DOT_DOT_DOT_TOKEN => {
                Some(containing == k::PARAMETER || finder.kind(grandparent) == k::ARRAY_BINDING_PATTERN)
            }
            k::PUBLIC_KEYWORD | k::PRIVATE_KEYWORD | k::PROTECTED_KEYWORD => {
                Some(containing == k::PARAMETER && finder.kind(grandparent) != k::CONSTRUCTOR)
            }
            k::AS_KEYWORD => Some(matches!(containing, k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER | k::NAMESPACE_IMPORT)),
            k::GET_KEYWORD | k::SET_KEYWORD => Some(!self.is_from_object_type_declaration(finder, token)),
            k::IDENTIFIER => {
                if matches!(containing, k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER)
                    && finder.tree.child(parent, F::Name) == token
                    && finder.written_node(token).id == token
                    && {
                        let node = finder.node(token);
                        self.text_u16(node) == utf16("type").as_slice()
                    }
                {
                    Some(false)
                } else if finder.ancestor(parent, |f, n| Ok(f.kind(n) == k::VARIABLE_DECLARATION)).is_some()
                    && line_end_position(finder.text, finder.end(token)) < position
                {
                    Some(false)
                } else {
                    None
                }
            }
            k::CLASS_KEYWORD
            | k::ENUM_KEYWORD
            | k::INTERFACE_KEYWORD
            | k::FUNCTION_KEYWORD
            | k::VAR_KEYWORD
            | k::IMPORT_KEYWORD
            | k::LET_KEYWORD
            | k::CONST_KEYWORD
            | k::INFER_KEYWORD => Some(true),
            k::TYPE_KEYWORD => Some(containing != k::IMPORT_SPECIFIER),
            k::ASTERISK_TOKEN => Some(function_like(containing) && containing != k::METHOD_DECLARATION),
            _ => None,
        };
        if let Some(answer) = answer {
            return answer;
        }
        let keyword = self.keyword_for_token(finder, token);
        if is_class_member_completion_keyword(keyword) && self.is_from_object_type_declaration(finder, token) {
            return false;
        }
        if self.is_constructor_parameter_completion(finder, token)
            && (kind != k::IDENTIFIER || is_parameter_property_modifier(keyword) || finder.is_editing(token, position))
        {
            return false;
        }
        match keyword {
            k::ABSTRACT_KEYWORD
            | k::CLASS_KEYWORD
            | k::CONST_KEYWORD
            | k::DECLARE_KEYWORD
            | k::ENUM_KEYWORD
            | k::FUNCTION_KEYWORD
            | k::INTERFACE_KEYWORD
            | k::LET_KEYWORD
            | k::PRIVATE_KEYWORD
            | k::PROTECTED_KEYWORD
            | k::PUBLIC_KEYWORD
            | k::STATIC_KEYWORD
            | k::VAR_KEYWORD => return true,
            k::ASYNC_KEYWORD => return containing == k::PROPERTY_DECLARATION,
            _ => {}
        }
        let class = finder.ancestor(parent, |f, n| Ok(matches!(f.kind(n), k::CLASS_DECLARATION | k::CLASS_EXPRESSION)));
        let terminated = |finder: &Finder, end: usize| kind != k::EQUALS_TOKEN && (kind == k::SEMICOLON_TOKEN || !finder.same_line(finder.end(token), end));
        if class.is_some() && Some(token) == previous && terminated(finder, position) {
            return false;
        }
        let property = finder.ancestor(parent, |f, n| Ok(f.kind(n) == k::PROPERTY_DECLARATION));
        if let (Some(property), Some(previous)) = (property, previous) {
            let outer = finder.parent(finder.parent(previous));
            if previous != token && matches!(finder.kind(outer), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) && position <= finder.end(previous) {
                if terminated(finder, finder.end(previous)) {
                    return false;
                }
                if kind != k::EQUALS_TOKEN
                    && (finder.tree.child(property, F::Initializer) != 0 || finder.tree.child(property, F::Type) != 0)
                {
                    return true;
                }
            }
        }
        self.is_declaration_name_token(finder, token)
            && containing != k::SHORTHAND_PROPERTY_ASSIGNMENT
            && containing != k::JSX_ATTRIBUTE
            && !(matches!(containing, k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION | k::TYPE_PARAMETER)
                && (Some(token) != previous || previous.is_some_and(|p| position > finder.end(p))))
    }

    // ---- imports -------------------------------------------------------------------------------

    fn import_statement_completion(&mut self, finder: &mut Finder, token: NodeId) -> ImportStatement {
        let mut result = ImportStatement { keyword: None, keyword_only: false, has_replacement: false };
        let parent = finder.parent(token);
        let parent_kind = finder.kind(parent);
        let kind = finder.kind(token);
        let empty_specifier = |c: &mut Checker, finder: &Finder, specifier: NodeId| -> bool {
            if specifier == 0 {
                return true;
            }
            let node = finder.node(specifier);
            if c.node_is_missing(node) {
                return true;
            }
            let expression = if c.kind(node) == k::EXTERNAL_MODULE_REFERENCE { c.expression(node) } else { node };
            !(matches!(c.kind(expression), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) && !c.text_u16(expression).is_empty())
        };
        let candidate: Option<NodeId> = 'candidate: {
            if parent_kind == k::IMPORT_EQUALS_DECLARATION {
                if kind == k::IDENTIFIER && finder.last_token(parent) != Some(token) {
                    result.keyword = Some(k::FROM_KEYWORD);
                    result.keyword_only = true;
                    break 'candidate None;
                }
                result.keyword = (kind != k::TYPE_KEYWORD).then_some(k::TYPE_KEYWORD);
                let reference = finder.tree.child(parent, F::ModuleReference);
                break 'candidate empty_specifier(self, finder, reference).then_some(parent);
            }
            if parent_kind == k::IMPORT_SPECIFIER {
                let bindings = finder.parent(parent);
                let type_only = finder.tree.node(parent).aux == u32::from(k::TYPE_KEYWORD)
                    || finder.tree.child(parent, F::Name) == token && matches!(kind, k::IDENTIFIER | k::TYPE_KEYWORD);
                if type_only && self.can_complete_from_bindings(finder, bindings) {
                    break 'candidate Some(parent);
                }
            }
            if matches!(parent_kind, k::NAMED_IMPORTS | k::NAMESPACE_IMPORT) {
                let clause = finder.parent(parent);
                if finder.tree.node(clause).aux != u32::from(k::TYPE_KEYWORD)
                    && matches!(kind, k::OPEN_BRACE_TOKEN | k::IMPORT_KEYWORD | k::COMMA_TOKEN)
                {
                    result.keyword = Some(k::TYPE_KEYWORD);
                }
                if self.can_complete_from_bindings(finder, parent) {
                    if matches!(kind, k::CLOSE_BRACE_TOKEN | k::IDENTIFIER) {
                        result.keyword_only = true;
                        result.keyword = Some(k::FROM_KEYWORD);
                    } else {
                        break 'candidate Some(finder.parent(clause));
                    }
                }
                break 'candidate None;
            }
            if parent_kind == k::EXPORT_DECLARATION && kind == k::ASTERISK_TOKEN
                || parent_kind == k::NAMED_EXPORTS && kind == k::CLOSE_BRACE_TOKEN
            {
                result.keyword_only = true;
                result.keyword = Some(k::FROM_KEYWORD);
                break 'candidate None;
            }
            if kind == k::IMPORT_KEYWORD && parent_kind == k::SOURCE_FILE {
                result.keyword = Some(k::TYPE_KEYWORD);
                break 'candidate Some(token);
            }
            if kind == k::IMPORT_KEYWORD && parent_kind == k::IMPORT_DECLARATION {
                result.keyword = Some(k::TYPE_KEYWORD);
                let specifier = finder.tree.child(parent, F::ModuleSpecifier);
                break 'candidate empty_specifier(self, finder, specifier).then_some(parent);
            }
            None
        };
        if let Some(candidate) = candidate {
            let top = finder
                .ancestor(candidate, |f, n| {
                    Ok(matches!(f.kind(n), k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION | k::JS_DOC_IMPORT_TAG))
                })
                .unwrap_or(candidate);
            let start = finder.start(top);
            result.has_replacement = finder.same_line(start, finder.end(top)) || {
                let mut split = 0;
                if matches!(finder.kind(top), k::IMPORT_DECLARATION | k::JS_DOC_IMPORT_TAG) {
                    let clause = finder.tree.child(top, F::ImportClause);
                    let bindings = if clause != 0 { finder.tree.child(clause, F::NamedBindings) } else { 0 };
                    split = self.invalid_import_specifier(finder, bindings);
                    if split == 0 {
                        split = finder.tree.child(top, F::ModuleSpecifier);
                    }
                } else if finder.kind(top) == k::IMPORT_EQUALS_DECLARATION {
                    split = finder.tree.child(top, F::ModuleReference);
                }
                split != 0 && {
                    let first = finder.cst.first_token(top);
                    first.is_some_and(|first| {
                        let start = finder.start(first);
                        finder.same_line(start, finder.pos(split))
                    })
                }
            };
        }
        result
    }

    fn invalid_import_specifier(&mut self, finder: &mut Finder, bindings: NodeId) -> NodeId {
        if bindings == 0 || finder.kind(bindings) != k::NAMED_IMPORTS {
            return 0;
        }
        for element in finder.tree.elements(bindings, F::Elements).to_vec() {
            if finder.tree.child(element, F::PropertyName) != 0 {
                continue;
            }
            let name = finder.node(finder.tree.child(element, F::Name));
            let text = self.text_u16(name);
            let non_contextual = string_to_token(text)
                .is_some_and(|t| ferroedit_ts_syntax::scanner::is_keyword(t) && !is_contextual_keyword(t));
            if non_contextual {
                let position = finder.tree.node(name.id).pos as usize;
                let preceding = finder.cst.preceding_token(position, Some(bindings), false);
                if preceding.is_none_or(|p| finder.kind(p) != k::COMMA_TOKEN) {
                    return element;
                }
            }
        }
        0
    }

    fn can_complete_from_bindings(&mut self, finder: &mut Finder, bindings: NodeId) -> bool {
        let clause = finder.parent(bindings);
        let declaration = finder.parent(clause);
        let specifier = finder.tree.child(declaration, F::ModuleSpecifier);
        let empty = specifier == 0 || {
            let node = finder.node(specifier);
            self.node_is_missing(node) || self.text_u16(node).is_empty()
        };
        if !empty || finder.tree.child(clause, F::Name) != 0 {
            return false;
        }
        if finder.kind(bindings) == k::NAMED_IMPORTS {
            let invalid = self.invalid_import_specifier(finder, bindings);
            let elements = finder.tree.elements(bindings, F::Elements);
            let valid = if invalid != 0 {
                elements.iter().position(|&e| e == invalid).unwrap_or(elements.len())
            } else {
                elements.len()
            };
            return valid < 2;
        }
        true
    }

    // ---- contextual types ----------------------------------------------------------------------

    pub(crate) fn contextual_type_from_parent(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        let mut parent = self.parent(node);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            parent = self.parent(parent);
        }
        match self.kind(parent) {
            k::NEW_EXPRESSION => self.contextual_type_for_service(parent, flags),
            k::BINARY_EXPRESSION => {
                let operator = self.child(parent, F::OperatorToken);
                if is_equality_operator(self.kind(operator)) {
                    let right = self.child(parent, F::Right);
                    let other = if node == right { self.child(parent, F::Left) } else { right };
                    Some(self.get_type_of_node(other))
                } else {
                    self.contextual_type_for_service(node, flags)
                }
            }
            k::CASE_CLAUSE => Some(self.switched_type(parent)),
            _ => self.contextual_type_for_service(node, flags),
        }
    }

    pub(crate) fn switched_type(&mut self, clause: Node) -> TypeId {
        let block = self.parent(clause);
        let statement = self.parent(block);
        let expression = self.expression(statement);
        self.get_type_of_node(expression)
    }

    fn completion_contextual_type(&mut self, finder: &mut Finder, previous: NodeId, position: usize) -> Option<TypeId> {
        let parent = finder.parent(previous);
        let parent_kind = finder.kind(parent);
        match finder.kind(previous) {
            k::IDENTIFIER => {
                let node = finder.written_node(previous);
                self.contextual_type_from_parent(node, 0)
            }
            k::EQUALS_TOKEN => {
                let parent = finder.written_node(parent);
                match parent_kind {
                    k::VARIABLE_DECLARATION => {
                        let initializer = self.initializer(parent);
                        if initializer.is_some() { self.contextual_type_for_service(initializer, 0) } else { None }
                    }
                    k::BINARY_EXPRESSION => {
                        let left = self.child(parent, F::Left);
                        Some(self.get_type_of_node(left))
                    }
                    k::JSX_ATTRIBUTE => self.contextual_type_for_jsx_attribute(parent, 0),
                    _ => None,
                }
            }
            k::NEW_KEYWORD => {
                let parent = finder.written_node(parent);
                self.contextual_type_for_service(parent, 0)
            }
            k::CASE_KEYWORD => (parent_kind == k::CASE_CLAUSE).then(|| {
                let parent = finder.written_node(parent);
                self.switched_type(parent)
            }),
            k::OPEN_BRACE_TOKEN => {
                let outer = finder.kind(finder.parent(parent));
                if parent_kind == k::JSX_EXPRESSION && !matches!(outer, k::JSX_ELEMENT | k::JSX_FRAGMENT) {
                    let attribute = finder.written_node(finder.parent(parent));
                    self.contextual_type_for_jsx_attribute(attribute, 0)
                } else {
                    None
                }
            }
            kind => {
                if let Some(info) = self.immediate_argument_info(finder, previous, position) {
                    if !info.type_parameter_list {
                        if let Invocation::Call(call) = info.invocation {
                            return self.contextual_type_for_argument_at_index(call, info.argument_index);
                        }
                    }
                }
                if is_equality_operator(kind) && parent_kind == k::BINARY_EXPRESSION {
                    let binary = finder.written_node(parent);
                    let operator = self.child(binary, F::OperatorToken);
                    if is_equality_operator(self.kind(operator)) {
                        let left = self.child(binary, F::Left);
                        return Some(self.get_type_of_node(left));
                    }
                }
                if (previous as usize) >= finder.written {
                    if (parent as usize) >= finder.written {
                        return None;
                    }
                    let parent = finder.node(parent);
                    return self.contextual_type_of_token(parent, 4).or_else(|| self.contextual_type_of_token(parent, 0));
                }
                let node = finder.node(previous);
                self.contextual_type_for_service(node, 4).or_else(|| self.contextual_type_for_service(node, 0))
            }
        }
    }
}

/// Whether a location is the `this` keyword made for the lookup inside a `this` type.
fn is_this_type_token(finder: &Finder, location: NodeId) -> bool {
    location as usize >= finder.written && finder.kind(location) == k::THIS_KEYWORD
}

pub(crate) fn is_equality_operator(kind: u16) -> bool {
    matches!(
        kind,
        k::EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN | k::EQUALS_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN
    )
}

fn is_type_element(kind: u16) -> bool {
    matches!(
        kind,
        k::CONSTRUCT_SIGNATURE
            | k::CALL_SIGNATURE
            | k::PROPERTY_SIGNATURE
            | k::METHOD_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::NOT_EMITTED_TYPE_ELEMENT
    )
}

fn is_object_type_declaration(kind: u16) -> bool {
    matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION | k::TYPE_LITERAL)
}

/// The last position of the line, before its break.
fn line_end_position(text: &[u16], position: usize) -> usize {
    let mut end = position;
    while end < text.len() && !chars::is_line_break(i32::from(text[end])) {
        end += 1;
    }
    end
}

fn trim(text: &[u16]) -> &[u16] {
    let blank = |c: &u16| char::from_u32(u32::from(*c)).is_some_and(|c| chars::is_white_space_like(c as i32));
    let start = text.iter().position(|c| !blank(c)).unwrap_or(text.len());
    let end = text.iter().rposition(|c| !blank(c)).map_or(start, |i| i + 1);
    &text[start..end]
}

/// `parseInt` of a numeric literal's text.
fn parse_int(text: &str) -> f64 {
    let (digits, radix) = match text.get(..2) {
        Some("0x" | "0X") => (&text[2..], 16),
        _ => (text, 10),
    };
    let mut value = 0.0;
    let mut any = false;
    for c in digits.chars() {
        let Some(digit) = c.to_digit(radix) else { break };
        value = value * f64::from(radix) + f64::from(digit);
        any = true;
    }
    if any {
        value
    } else {
        f64::NAN
    }
}

/// The identifiers and literal names of a file, in the order `initializeNameTable` meets them.
fn name_table(tree: &ferroedit_ts_syntax::ast::Tree, node: NodeId, add: &mut impl FnMut(Vec<u16>, usize)) {
    let mut children = Vec::new();
    tree.for_each_child(node, &mut |id| {
        children.push(id);
        false
    });
    children.extend(tree.js_doc(node).iter().copied());
    for child in children {
        let kind = tree.kind(child);
        let parent = tree.node(child).parent;
        let parent_kind = tree.kind(parent);
        let tag_name = (k::JS_DOC_TAG..=k::JS_DOC_IMPORT_TAG).contains(&parent_kind) && tree.child(parent, F::TagName) == child;
        let text = || tree.text(child).to_vec();
        if kind == k::IDENTIFIER && !tag_name && !tree.text(child).is_empty() || kind == k::PRIVATE_IDENTIFIER {
            add(text(), tree.node(child).pos as usize);
        } else if matches!(kind, k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
            let literal_is_name = u::is_declaration(tree, parent) && tree.child(parent, F::Name) == child
                || parent_kind == k::EXTERNAL_MODULE_REFERENCE
                || parent_kind == k::ELEMENT_ACCESS_EXPRESSION && tree.child(parent, F::ArgumentExpression) == child
                || parent_kind == k::COMPUTED_PROPERTY_NAME && u::is_declaration(tree, tree.node(parent).parent);
            if literal_is_name {
                add(text(), tree.node(child).pos as usize);
            }
        }
        name_table(tree, child, add);
    }
}

#[derive(Default)]
pub(crate) struct CaseTracker {
    strings: Vec<Vec<u16>>,
    numbers: Vec<f64>,
    big_ints: Vec<Vec<u16>>,
}

impl CaseTracker {
    pub(crate) fn has(&self, value: &Literal) -> bool {
        match value {
            Literal::String(s) => self.strings.contains(s),
            Literal::Number(n) => self.numbers.iter().any(|&x| x == *n),
            Literal::BigInt(_, digits) => self.big_ints.contains(digits),
        }
    }
}

struct ImportStatement {
    keyword: Option<u16>,
    keyword_only: bool,
    has_replacement: bool,
}

/// What one of the kinds of completion says about a position.
pub(crate) enum Outcome {
    /// Not this kind of position.
    Next,
    Found,
    Nothing,
}
