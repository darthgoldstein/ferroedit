//! `createPrinter`. Positions are `i64` here, with -1 for a made node, as TypeScript has them.

use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::ast::{bits, flags, NodeId, Tree};
use ferroedit_ts_syntax::ast::FileReference;
use ferroedit_ts_syntax::chars::{leading_comment_ranges, shebang_end, skip_trivia_ex, trailing_comment_ranges, CommentRange};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::scanner::token_to_string;
use ferroedit_ts_syntax::schema::F;

use crate::node::{emit as ef, list as lf, EmitNode, EmitNodes, Substitutions, SYNTHESIZED};
use crate::text::{escape_jsx_attribute_string, escape_non_ascii_string, escape_string};
use crate::source_map::Generator;
use crate::writer::{Writer, INDENT_SIZE};

#[derive(Clone, Debug)]
pub struct PrinterOptions {
    pub crlf: bool,
    pub remove_comments: bool,
    /// The `ScriptTarget` compiled for, 0 where the printer is not told.
    pub target: u32,
    pub never_ascii_escape: bool,
    /// A declaration file: only `/**` and `/*!` comments are written (`onlyPrintJsDocStyle`)
    /// and braces are not mapped (`omitBraceSourceMapPositions`).
    pub declaration_file: bool,
}

impl Default for PrinterOptions {
    fn default() -> PrinterOptions {
        PrinterOptions { crlf: false, remove_comments: false, target: 0, never_ascii_escape: false, declaration_file: false }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Hint {
    Expression,
    Unspecified,
    MappedTypeParameter,
    EmbeddedStatement,
    JsxAttributeValue,
    ImportTypeAttributes,
}

#[derive(Clone, Debug)]
struct List {
    nodes: Vec<NodeId>,
    pos: i64,
    end: i64,
    trailing_comma: bool,
}

pub struct Printer<'a> {
    tree: &'a Tree,
    text: &'a [u16],
    emit_nodes: &'a EmitNodes,
    options: PrinterOptions,
    writer: Writer,
    line_starts: Vec<usize>,
    container_pos: i64,
    container_end: i64,
    declaration_list_container_end: i64,
    comments_disabled: bool,
    has_written_comment: bool,
    /// (position of the node, end of its detached comments)
    detached: Vec<(i64, usize)>,
    next_list_element_pos: i64,
    /// Set by the transforms.
    /// The helper functions written ahead of the statements.
    pub helpers: &'a [&'static str],
    /// Those written at the start of a function body.
    pub block_helpers: Option<&'a HashMap<NodeId, String>>,
    /// Whether the next list is of expressions, where names are substituted.
    expression_list: bool,
    pub substitutions: Option<&'a Substitutions>,
    /// Where the positions written come from, when a source map is wanted.
    pub source_map: Option<&'a mut Generator>,
    mappings_disabled: bool,
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn is_break(c: u16) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}

fn is_blank(c: u16) -> bool {
    ferroedit_ts_syntax::chars::is_white_space_like(i32::from(c))
}

pub(crate) fn line_starts(text: &[u16]) -> Vec<usize> {
    let mut starts = vec![0];
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if is_break(c) {
            if c == 13 && text.get(i + 1) == Some(&10) {
                i += 1;
            }
            starts.push(i + 1);
        }
        i += 1;
    }
    starts
}

/// One of the files that are written as one.
pub struct BundleFile<'a> {
    pub tree: &'a Tree,
    pub text: &'a [u16],
    pub nodes: &'a EmitNodes,
    pub substitutions: &'a Substitutions,
    pub helpers: &'a [&'static str],
    pub block_helpers: &'a HashMap<NodeId, String>,
    /// What the source map knows the file by.
    pub key: usize,
    /// Whether the source map tells of the file at all.
    pub mapped: bool,
}

/// The files as `printer.writeBundle` writes them. `gathered` puts the helpers of them all
/// ahead of the first; otherwise each file defines those that none before it did.
pub fn print_bundle(
    files: &[BundleFile], options: &PrinterOptions, emit_helpers: bool, gathered: bool, mut source_map: Option<&mut Generator>,
    head: &[Vec<u16>],
) -> Vec<u16> {
    let mut writer = Writer::new(if options.crlf { "\r\n" } else { "\n" });
    if let Some((file, end)) = files.iter().find_map(|f| shebang_end(f.text).map(|end| (f, end))) {
        writer.write_comment(&file.text[..end]);
        writer.write_line(false);
    }
    // Each directive is written once, ahead of everything.
    let mut seen: HashSet<Vec<u16>> = HashSet::default();
    for file in files {
        let mut printer = Printer::new(file.tree, file.text, file.nodes, options.clone());
        printer.writer = writer;
        printer.substitutions = Some(file.substitutions);
        let mut directives = Vec::new();
        for statement in printer.elements(file.tree.root, F::Statements) {
            if !printer.is_prologue(statement) {
                break;
            }
            if seen.insert(file.tree.text(printer.child(statement, F::Expression)).to_vec()) {
                directives.push(statement);
            }
        }
        if let Some(map) = source_map.as_deref_mut().filter(|_| !directives.is_empty() && file.mapped) {
            map.set_source(file.key);
            printer.source_map = Some(map);
        }
        for statement in directives {
            printer.writer.write_line(false);
            printer.emit(statement);
        }
        writer = printer.writer;
    }
    let mut written: HashSet<&str> = HashSet::default();
    let mut define = |writer: &mut Writer, helpers: &[&'static str]| {
        for &helper in helpers {
            if written.insert(helper) {
                for line in helper.split('\n').filter(|l| !l.is_empty()) {
                    writer.write_line(false);
                    writer.write(&units(line));
                }
            }
        }
    };
    if emit_helpers && gathered {
        for file in files {
            define(&mut writer, file.helpers);
        }
    }
    // The reference comments of all the files stand together.
    for line in head {
        writer.write_line(false);
        writer.write_comment(line);
        writer.write_line(false);
    }
    for file in files {
        let mut printer = Printer::new(file.tree, file.text, file.nodes, options.clone());
        printer.substitutions = Some(file.substitutions);
        if emit_helpers {
            printer.block_helpers = Some(file.block_helpers);
        }
        let own: Vec<&'static str> =
            if emit_helpers && !gathered { file.helpers.iter().copied().filter(|h| !written.contains(h)).collect() } else { Vec::new() };
        written.extend(own.iter().copied());
        printer.helpers = &own;
        if let Some(map) = source_map.as_deref_mut().filter(|_| file.mapped) {
            map.set_source(file.key);
            printer.source_map = Some(map);
        }
        printer.writer = writer;
        printer.source_file(file.tree.root);
        writer = printer.writer;
    }
    writer.out
}

/// The whole file as `printer.printFile` writes it.
pub fn print_file(tree: &Tree, text: &[u16], emit_nodes: &EmitNodes, options: PrinterOptions) -> Vec<u16> {
    Printer::new(tree, text, emit_nodes, options).print()
}

impl<'a> Printer<'a> {
    pub fn new(tree: &'a Tree, text: &'a [u16], emit_nodes: &'a EmitNodes, options: PrinterOptions) -> Printer<'a> {
        Printer {
            tree,
            text,
            emit_nodes,
            writer: Writer::new(if options.crlf { "\r\n" } else { "\n" }),
            comments_disabled: options.remove_comments,
            options,
            line_starts: line_starts(text),
            container_pos: -1,
            container_end: -1,
            declaration_list_container_end: -1,
            has_written_comment: false,
            detached: Vec::new(),
            next_list_element_pos: -2,
            substitutions: None,
            expression_list: false,
            helpers: &[],
            block_helpers: None,
            source_map: None,
            mappings_disabled: false,
        }
    }

    /// `printFile`
    pub fn print(mut self) -> Vec<u16> {
        self.source_file_text(self.tree.root);
        self.writer.out
    }

    fn source_file_text(&mut self, root: NodeId) {
        if let Some(end) = shebang_end(self.text) {
            let shebang = &self.text[..end];
            self.writer.write_comment(shebang);
            self.writer.write_line(false);
        }
        let statements = self.elements(root, F::Statements);
        for &statement in &statements {
            if !self.is_prologue(statement) {
                break;
            }
            self.writer.write_line(false);
            self.emit(statement);
        }
        self.source_file(root);
    }

    // ---- nodes -------------------------------------------------------------------------------

    fn kind(&self, n: NodeId) -> u16 {
        self.tree.kind(n)
    }

    fn pos(&self, n: NodeId) -> i64 {
        match self.tree.node(n).pos {
            SYNTHESIZED => -1,
            p => i64::from(p),
        }
    }

    fn end(&self, n: NodeId) -> i64 {
        match self.tree.node(n).end {
            SYNTHESIZED => -1,
            p => i64::from(p),
        }
    }

    fn range(&self, n: NodeId) -> (i64, i64) {
        (self.pos(n), self.end(n))
    }

    fn synthesized(&self, n: NodeId) -> bool {
        self.pos(n) < 0 || self.end(n) < 0
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.tree.child(n, field)
    }

    fn list(&self, n: NodeId, field: F) -> Option<List> {
        self.tree.list(n, field).map(|l| List {
            nodes: l.nodes.clone(),
            pos: i64::from(l.pos),
            end: i64::from(l.end),
            trailing_comma: l.has_trailing_comma,
        })
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.tree.elements(n, field).to_vec()
    }

    fn info(&self, n: NodeId) -> Option<&'a EmitNode> {
        self.emit_nodes.get(&n)
    }

    fn emit_flags(&self, n: NodeId) -> u32 {
        self.info(n).map_or(0, |e| e.flags)
    }

    fn original(&self, mut n: NodeId) -> NodeId {
        while let Some(original) = self.info(n).map(|e| e.original).filter(|&o| o != 0) {
            n = original;
        }
        n
    }

    fn comment_range(&self, n: NodeId) -> (i64, i64) {
        match self.info(n).and_then(|e| e.comment_range) {
            Some((pos, end)) => {
                let signed = |p: u32| if p == SYNTHESIZED { -1 } else { i64::from(p) };
                (signed(pos), signed(end))
            }
            None => self.range(n),
        }
    }

    fn starts_on_new_line(&self, n: NodeId) -> Option<bool> {
        self.info(n).and_then(|e| e.starts_on_new_line)
    }

    fn is_block(&self, n: NodeId) -> bool {
        self.kind(n) == k::BLOCK
    }

    fn is_json(&self) -> bool {
        self.tree.script_kind == 6
    }

    fn is_prologue(&self, n: NodeId) -> bool {
        self.kind(n) == k::EXPRESSION_STATEMENT && self.kind(self.child(n, F::Expression)) == k::STRING_LITERAL
    }

    // ---- positions and lines -----------------------------------------------------------------

    fn skip(&self, pos: i64) -> i64 {
        self.skip_with(pos, false)
    }

    fn skip_with(&self, pos: i64, stop_at_comments: bool) -> i64 {
        if pos < 0 {
            return pos;
        }
        skip_trivia_ex(self.text, pos as usize, false, stop_at_comments, false) as i64
    }

    fn line_of(&self, pos: i64) -> i64 {
        let pos = pos.max(0) as usize;
        match self.line_starts.binary_search(&pos) {
            Ok(line) => line as i64,
            Err(next) => next as i64 - 1,
        }
    }

    fn lines_between(&self, from: i64, to: i64) -> i64 {
        let (low, high, sign) = if from <= to { (from, to, 1) } else { (to, from, -1) };
        sign * (self.line_of(high) - self.line_of(low))
    }

    fn same_line(&self, a: i64, b: i64) -> bool {
        self.lines_between(a, b) == 0
    }

    fn start_of_range(&self, range: (i64, i64)) -> i64 {
        if range.0 < 0 { -1 } else { self.skip(range.0) }
    }

    fn single_line(&self, range: (i64, i64)) -> bool {
        self.same_line(self.start_of_range(range), range.1)
    }

    fn end_on_same_line_as_start(&self, a: (i64, i64), b: (i64, i64)) -> bool {
        self.same_line(a.1, self.start_of_range(b))
    }

    fn starts_on_same_line(&self, a: (i64, i64), b: (i64, i64)) -> bool {
        self.same_line(self.start_of_range(a), self.start_of_range(b))
    }

    // ---- writing -----------------------------------------------------------------------------

    fn punctuation(&mut self, s: &str) {
        self.writer.write_str(s);
    }

    fn keyword(&mut self, s: &str) {
        self.writer.write_str(s);
    }

    fn space(&mut self) {
        self.writer.space();
    }

    fn line(&mut self) {
        self.writer.write_line(false);
    }

    fn lines(&mut self, count: i64) {
        for i in 0..count {
            self.writer.write_line(i > 0);
        }
    }

    fn semicolon(&mut self) {
        self.writer.write_str(";");
    }

    fn token_text(&mut self, token: u16, pos: i64) -> i64 {
        let text = token_to_string(token);
        self.writer.write_str(text);
        if pos < 0 { pos } else { pos + text.len() as i64 }
    }

    /// `emitTokenWithSourceMap`
    fn mapped_token(&mut self, token: u16, pos: i64, context: NodeId) -> i64 {
        if self.source_map.is_none() || self.mappings_disabled {
            return self.token_text(token, pos);
        }
        let flags = self.emit_flags(context);
        let range = if token == k::CLOSE_BRACE_TOKEN { self.info(context).and_then(|e| e.close_brace_range) } else { None };
        // A synthesized end of the range maps to nothing.
        let place = |at: u32| if at == crate::node::SYNTHESIZED { -1 } else { i64::from(at) };
        let mapped = range.map_or(pos, |r| place(r.0));
        let mapped = if mapped < 0 { mapped } else { self.skip(mapped) };
        let pos = if pos < 0 { pos } else { self.skip(pos) };
        if flags & ef::NO_TOKEN_LEADING_SOURCE_MAPS == 0 {
            self.map_position(mapped);
        }
        let pos = self.token_text(token, pos);
        let pos = range.map_or(pos, |r| place(r.1));
        if flags & ef::NO_TOKEN_TRAILING_SOURCE_MAPS == 0 {
            self.map_position(pos);
        }
        pos
    }

    /// The nearest node of the parsed tree that `n` was made from, or `n` itself.
    fn parse_node(&self, n: NodeId) -> Option<NodeId> {
        let original = self.original(n);
        (!self.synthesized(original)).then_some(original)
    }

    /// `emitTokenWithComment`
    fn token(&mut self, token: u16, pos: i64, context: NodeId) -> i64 {
        self.token_indented(token, pos, context, false)
    }

    fn token_indented(&mut self, token: u16, mut pos: i64, context: NodeId, indent_leading: bool) -> i64 {
        let similar = self.parse_node(context).is_some_and(|p| self.kind(p) == self.kind(context));
        let start = pos;
        if similar {
            pos = self.skip(pos);
        }
        if similar && self.pos(context) != start {
            let indent = indent_leading && !self.same_line(start, pos);
            if indent {
                self.writer.increase_indent();
            }
            self.leading_comments_of_position(start);
            if indent {
                self.writer.decrease_indent();
            }
        }
        // Of the tokens written with comments, only braces are mapped.
        pos = if matches!(token, k::OPEN_BRACE_TOKEN | k::CLOSE_BRACE_TOKEN) && !self.options.declaration_file {
            self.mapped_token(token, pos, context)
        } else {
            self.token_text(token, pos)
        };
        if similar && self.end(context) != pos {
            let jsx = self.kind(context) == k::JSX_EXPRESSION;
            self.trailing_comments_of_position(pos, !jsx, jsx);
        }
        pos
    }

    // ---- the pipeline ------------------------------------------------------------------------

    fn emit(&mut self, n: NodeId) {
        if n != 0 {
            self.pipeline(Hint::Unspecified, n);
        }
    }

    fn expression(&mut self, mut n: NodeId) {
        if let Some(&substitute) = self.substitutions.and_then(|s| s.get(&n)) {
            n = substitute;
        }
        if n != 0 {
            self.pipeline(Hint::Expression, n);
        }
    }

    fn pipeline(&mut self, hint: Hint, n: NodeId) {
        if self.kind(n) == k::SOURCE_FILE {
            self.node(hint, n);
            return;
        }
        if self.comments_disabled {
            self.mapped_node(hint, n);
            return;
        }
        let saved = (self.container_pos, self.container_end, self.declaration_list_container_end);
        let flags = self.emit_flags(n);
        let range = self.comment_range(n);
        self.leading_comments_of_node(n, flags, range);
        if let Some(info) = self.info(n) {
            for comment in &info.leading_comments {
                // A trailing line feed marks a comment that ends its line.
                let line = comment.last() == Some(&10);
                let comment = &comment[..comment.len() - usize::from(line)];
                let written = [units("/*"), comment.to_vec(), units("*/")].concat();
                if line {
                    // Each line of it stands at the indentation.
                    for (i, part) in written.split(|&c| c == 10).enumerate() {
                        if i > 0 {
                            self.writer.write_line(true);
                        }
                        self.writer.write_comment(part);
                    }
                    self.writer.write_line(false);
                } else {
                    self.writer.write_comment(&written);
                    self.space();
                }
            }
        }
        if flags & ef::NO_NESTED_COMMENTS != 0 {
            self.comments_disabled = true;
        }
        self.mapped_node(hint, n);
        if flags & ef::NO_NESTED_COMMENTS != 0 {
            self.comments_disabled = false;
        }
        if let Some(info) = self.info(n) {
            for comment in &info.trailing_comments {
                if !self.writer.is_at_start_of_line() {
                    self.space();
                }
                self.writer.write_comment(&[units("/*"), comment.clone(), units("*/")].concat());
            }
        }
        self.trailing_comments_of_node(n, flags, range, saved);
        if let Some(type_range) = self.type_range(n) {
            self.trailing_comments_of_node(n, flags, type_range, saved);
        }
    }

    // ---- the source map ----------------------------------------------------------------------

    /// `pipelineEmitWithSourceMaps`
    fn mapped_node(&mut self, hint: Hint, n: NodeId) {
        if self.source_map.is_none() || self.mappings_disabled {
            return self.node(hint, n);
        }
        let flags = self.emit_flags(n);
        let (pos, end) = match self.info(n).and_then(|e| e.source_map_range) {
            Some((pos, end)) => {
                let signed = |p: u32| if p == SYNTHESIZED { -1 } else { i64::from(p) };
                (signed(pos), signed(end))
            }
            None => self.range(n),
        };
        let mapped = self.kind(n) != k::NOT_EMITTED_STATEMENT;
        if mapped && flags & ef::NO_LEADING_SOURCE_MAP == 0 && pos >= 0 {
            self.map_position(self.skip(pos));
        }
        if flags & ef::NO_NESTED_SOURCE_MAPS != 0 {
            self.mappings_disabled = true;
        }
        self.node(hint, n);
        if flags & ef::NO_NESTED_SOURCE_MAPS != 0 {
            self.mappings_disabled = false;
        }
        if mapped && flags & ef::NO_TRAILING_SOURCE_MAP == 0 && end >= 0 {
            self.map_position(end);
        }
    }

    /// `emitPos`
    fn map_position(&mut self, pos: i64) {
        if self.mappings_disabled || pos < 0 || self.source_map.is_none() {
            return;
        }
        let line = self.line_of(pos) as usize;
        let column = pos as usize - self.line_starts[line];
        let (generated_line, generated_column) = (self.writer.line, self.writer.column() as u32);
        if let Some(map) = &mut self.source_map {
            map.add(generated_line, generated_column, line as u32, column as u32);
        }
    }

    fn type_range(&self, n: NodeId) -> Option<(i64, i64)> {
        let (pos, end) = self.info(n)?.type_range?;
        Some((i64::from(pos), i64::from(end)))
    }

    fn node(&mut self, hint: Hint, n: NodeId) {
        let kind = self.kind(n);
        match hint {
            Hint::MappedTypeParameter => {
                self.emit(self.child(n, F::Name));
                self.space();
                self.keyword("in");
                self.space();
                self.emit(self.child(n, F::Constraint));
                return;
            }
            Hint::ImportTypeAttributes => return self.import_type_attributes(n),
            Hint::EmbeddedStatement => return self.punctuation(";"),
            Hint::JsxAttributeValue => return self.literal(n, true),
            _ => {}
        }
        match kind {
            k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE | k::TEMPLATE_TAIL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL
            | k::REGULAR_EXPRESSION_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL => self.literal(n, false),
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER => self.identifier(n),
            k::QUALIFIED_NAME => {
                self.entity_name(self.child(n, F::Left));
                self.punctuation(".");
                self.emit(self.child(n, F::Right));
            }
            k::COMPUTED_PROPERTY_NAME => {
                self.punctuation("[");
                self.expression(self.child(n, F::Expression));
                self.punctuation("]");
            }
            k::TYPE_PARAMETER => {
                self.modifier_list(n);
                self.emit(self.child(n, F::Name));
                if self.child(n, F::Constraint) != 0 {
                    self.space();
                    self.keyword("extends");
                    self.space();
                    self.emit(self.child(n, F::Constraint));
                }
                if self.child(n, F::Default) != 0 {
                    self.space();
                    self.punctuation("=");
                    self.space();
                    self.emit(self.child(n, F::Default));
                }
            }
            k::PARAMETER => self.parameter(n),
            k::DECORATOR => {
                self.punctuation("@");
                self.expression(self.child(n, F::Expression));
            }
            k::PROPERTY_SIGNATURE => {
                self.modifier_list(n);
                self.emit(self.child(n, F::Name));
                self.emit(self.child(n, F::QuestionToken));
                self.type_annotation(self.child(n, F::Type));
                self.semicolon();
            }
            k::PROPERTY_DECLARATION => {
                self.decorators_and_modifiers(n, true);
                let (name, question, t) = (self.child(n, F::Name), self.child(n, F::QuestionToken), self.child(n, F::Type));
                self.emit(name);
                self.emit(question);
                self.emit(self.child(n, F::ExclamationToken));
                self.type_annotation(t);
                let after = if t != 0 { self.end(t) } else if question != 0 { self.end(question) } else { self.end(name) };
                self.initializer(self.child(n, F::Initializer), after, n);
                self.semicolon();
            }
            k::METHOD_SIGNATURE => {
                self.modifier_list(n);
                self.emit(self.child(n, F::Name));
                self.emit(self.child(n, F::QuestionToken));
                self.signature_head_and_empty_body(n);
            }
            k::METHOD_DECLARATION => {
                self.decorators_and_modifiers(n, true);
                self.emit(self.child(n, F::AsteriskToken));
                self.emit(self.child(n, F::Name));
                self.emit(self.child(n, F::QuestionToken));
                self.signature_and_body(n);
            }
            k::CLASS_STATIC_BLOCK_DECLARATION => {
                self.keyword("static");
                self.block_function_body(self.child(n, F::Body));
            }
            k::CONSTRUCTOR => {
                self.decorators_and_modifiers(n, false);
                self.keyword("constructor");
                self.signature_and_body(n);
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let pos = self.decorators_and_modifiers(n, true);
                self.token(if kind == k::GET_ACCESSOR { k::GET_KEYWORD } else { k::SET_KEYWORD }, pos, n);
                self.space();
                self.emit(self.child(n, F::Name));
                self.signature_and_body(n);
            }
            k::CALL_SIGNATURE => self.signature_head_and_empty_body(n),
            k::CONSTRUCT_SIGNATURE => {
                self.keyword("new");
                self.space();
                self.signature_head_and_empty_body(n);
            }
            k::INDEX_SIGNATURE => {
                self.decorators_and_modifiers(n, false);
                let parameters = self.list(n, F::Parameters);
                self.node_list(n, parameters, lf::INDEX_SIGNATURE_PARAMETERS);
                self.type_annotation(self.child(n, F::Type));
                self.semicolon();
            }
            k::TEMPLATE_LITERAL_TYPE_SPAN => {
                self.emit(self.child(n, F::Type));
                self.emit(self.child(n, F::Literal));
            }
            k::SEMICOLON_CLASS_ELEMENT => self.semicolon(),
            k::TYPE_PREDICATE => {
                let asserts = self.child(n, F::AssertsModifier);
                if asserts != 0 {
                    self.emit(asserts);
                    self.space();
                }
                self.emit(self.child(n, F::ParameterName));
                if self.child(n, F::Type) != 0 {
                    self.space();
                    self.keyword("is");
                    self.space();
                    self.emit(self.child(n, F::Type));
                }
            }
            k::TYPE_REFERENCE => {
                self.emit(self.child(n, F::TypeName));
                self.type_arguments(n);
            }
            k::FUNCTION_TYPE => self.function_type(n),
            k::CONSTRUCTOR_TYPE => {
                self.modifier_list(n);
                self.keyword("new");
                self.space();
                self.function_type(n);
            }
            k::TYPE_QUERY => {
                self.keyword("typeof");
                self.space();
                self.emit(self.child(n, F::ExprName));
                self.type_arguments(n);
            }
            k::TYPE_LITERAL => {
                self.punctuation("{");
                let format =
                    if self.emit_flags(n) & ef::SINGLE_LINE != 0 { lf::SINGLE_LINE_TYPE_LITERAL_MEMBERS } else { lf::MULTI_LINE_TYPE_LITERAL_MEMBERS };
                let members = self.list(n, F::Members);
                self.node_list(n, members, format | lf::NO_SPACE_IF_EMPTY);
                self.punctuation("}");
            }
            k::ARRAY_TYPE => {
                self.emit(self.child(n, F::ElementType));
                self.punctuation("[");
                self.punctuation("]");
            }
            k::REST_TYPE => {
                self.punctuation("...");
                self.emit(self.child(n, F::Type));
            }
            k::TUPLE_TYPE => {
                self.token(k::OPEN_BRACKET_TOKEN, self.pos(n), n);
                let format =
                    if self.emit_flags(n) & ef::SINGLE_LINE != 0 { lf::SINGLE_LINE_TUPLE_TYPE_ELEMENTS } else { lf::MULTI_LINE_TUPLE_TYPE_ELEMENTS };
                let elements = self.list(n, F::Elements);
                let end = elements.as_ref().map_or(-1, |l| l.end);
                self.node_list(n, elements, format | lf::NO_SPACE_IF_EMPTY);
                self.token(k::CLOSE_BRACKET_TOKEN, end, n);
            }
            k::NAMED_TUPLE_MEMBER => {
                self.emit(self.child(n, F::DotDotDotToken));
                let name = self.child(n, F::Name);
                self.emit(name);
                self.emit(self.child(n, F::QuestionToken));
                self.token(k::COLON_TOKEN, self.end(name), n);
                self.space();
                self.emit(self.child(n, F::Type));
            }
            k::OPTIONAL_TYPE => {
                self.emit(self.child(n, F::Type));
                self.punctuation("?");
            }
            k::UNION_TYPE | k::INTERSECTION_TYPE => {
                let types = self.list(n, F::Types);
                let format = if kind == k::UNION_TYPE { lf::UNION_TYPE_CONSTITUENTS } else { lf::INTERSECTION_TYPE_CONSTITUENTS };
                self.node_list(n, types, format);
            }
            k::CONDITIONAL_TYPE => {
                self.emit(self.child(n, F::CheckType));
                self.space();
                self.keyword("extends");
                self.space();
                self.emit(self.child(n, F::ExtendsType));
                self.space();
                self.punctuation("?");
                self.space();
                self.emit(self.child(n, F::TrueType));
                self.space();
                self.punctuation(":");
                self.space();
                self.emit(self.child(n, F::FalseType));
            }
            k::INFER_TYPE => {
                self.keyword("infer");
                self.space();
                self.emit(self.child(n, F::TypeParameter));
            }
            k::JS_DOC_ALL_TYPE => self.punctuation("*"),
            k::JS_DOC_UNKNOWN_TYPE => self.punctuation("?"),
            k::JS_DOC_NULLABLE_TYPE | k::JS_DOC_NON_NULLABLE_TYPE => {
                self.punctuation(if kind == k::JS_DOC_NULLABLE_TYPE { "?" } else { "!" });
                self.emit(self.child(n, F::Type));
            }
            k::JS_DOC_OPTIONAL_TYPE => {
                self.emit(self.child(n, F::Type));
                self.punctuation("=");
            }
            k::JS_DOC_FUNCTION_TYPE => {
                self.keyword("function");
                let parameters = self.list(n, F::Parameters);
                self.node_list(n, parameters, lf::PARAMETERS);
                self.punctuation(":");
                self.emit(self.child(n, F::Type));
            }
            k::JS_DOC_VARIADIC_TYPE => {
                self.punctuation("...");
                self.emit(self.child(n, F::Type));
            }
            k::PARENTHESIZED_TYPE => {
                self.punctuation("(");
                self.emit(self.child(n, F::Type));
                self.punctuation(")");
            }
            k::THIS_TYPE => self.keyword("this"),
            k::TYPE_OPERATOR => {
                let operator = self.tree.node(n).aux as u16;
                self.keyword(token_to_string(operator));
                self.space();
                self.emit(self.child(n, F::Type));
            }
            k::INDEXED_ACCESS_TYPE => {
                self.emit(self.child(n, F::ObjectType));
                self.punctuation("[");
                self.emit(self.child(n, F::IndexType));
                self.punctuation("]");
            }
            k::MAPPED_TYPE => self.mapped_type(n),
            k::LITERAL_TYPE => self.expression(self.child(n, F::Literal)),
            k::TEMPLATE_LITERAL_TYPE | k::TEMPLATE_EXPRESSION => {
                self.emit(self.child(n, F::Head));
                let spans = self.list(n, F::TemplateSpans);
                self.node_list(n, spans, lf::TEMPLATE_SPANS);
            }
            k::IMPORT_TYPE => {
                if self.tree.node(n).bits & bits::TYPE_OF != 0 {
                    self.keyword("typeof");
                    self.space();
                }
                self.keyword("import");
                self.punctuation("(");
                self.emit(self.child(n, F::Argument));
                let attributes = self.child(n, F::Attributes);
                if attributes != 0 {
                    self.punctuation(",");
                    self.space();
                    self.pipeline(Hint::ImportTypeAttributes, attributes);
                }
                self.punctuation(")");
                let qualifier = self.child(n, F::Qualifier);
                if qualifier != 0 {
                    self.punctuation(".");
                    self.emit(qualifier);
                }
                self.type_arguments(n);
            }
            k::OBJECT_BINDING_PATTERN => {
                self.punctuation("{");
                let elements = self.list(n, F::Elements);
                self.node_list(n, elements, lf::OBJECT_BINDING_PATTERN_ELEMENTS);
                self.punctuation("}");
            }
            k::ARRAY_BINDING_PATTERN => {
                self.punctuation("[");
                let elements = self.list(n, F::Elements);
                self.node_list(n, elements, lf::ARRAY_BINDING_PATTERN_ELEMENTS);
                self.punctuation("]");
            }
            k::BINDING_ELEMENT => {
                self.emit(self.child(n, F::DotDotDotToken));
                let property = self.child(n, F::PropertyName);
                if property != 0 {
                    self.emit(property);
                    self.punctuation(":");
                    self.space();
                }
                let name = self.child(n, F::Name);
                self.emit(name);
                self.initializer(self.child(n, F::Initializer), self.end(name), n);
            }
            k::TEMPLATE_SPAN => {
                self.expression(self.child(n, F::Expression));
                self.emit(self.child(n, F::Literal));
            }
            k::BLOCK => {
                let empty_single = self.tree.node(n).bits & bits::MULTI_LINE == 0 && self.is_empty_block(n);
                self.block_statements(n, empty_single);
            }
            k::VARIABLE_STATEMENT => {
                self.decorators_and_modifiers(n, false);
                self.emit(self.child(n, F::DeclarationList));
                self.semicolon();
            }
            k::EMPTY_STATEMENT => self.semicolon(),
            k::EXPRESSION_STATEMENT => {
                let expression = self.child(n, F::Expression);
                self.expression(expression);
                if !self.is_json() || self.synthesized(expression) {
                    self.semicolon();
                }
            }
            k::IF_STATEMENT => self.if_statement(n),
            k::DO_STATEMENT => {
                self.token(k::DO_KEYWORD, self.pos(n), n);
                let statement = self.child(n, F::Statement);
                self.embedded_statement(n, statement);
                if self.is_block(statement) {
                    self.space();
                } else {
                    self.line_or_space(n);
                }
                self.while_clause(n, self.end(statement));
                self.semicolon();
            }
            k::WHILE_STATEMENT => {
                self.while_clause(n, self.pos(n));
                self.embedded_statement(n, self.child(n, F::Statement));
            }
            k::FOR_STATEMENT => self.for_statement(n),
            k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => {
                let open = self.token(k::FOR_KEYWORD, self.pos(n), n);
                self.space();
                if kind == k::FOR_OF_STATEMENT {
                    let await_modifier = self.child(n, F::AwaitModifier);
                    if await_modifier != 0 {
                        self.emit(await_modifier);
                        self.space();
                    }
                }
                self.token(k::OPEN_PAREN_TOKEN, open, n);
                let initializer = self.child(n, F::Initializer);
                self.for_binding(initializer);
                self.space();
                let keyword = if kind == k::FOR_IN_STATEMENT { k::IN_KEYWORD } else { k::OF_KEYWORD };
                self.token(keyword, self.end(initializer), n);
                self.space();
                let expression = self.child(n, F::Expression);
                self.expression(expression);
                self.token(k::CLOSE_PAREN_TOKEN, self.end(expression), n);
                self.embedded_statement(n, self.child(n, F::Statement));
            }
            k::CONTINUE_STATEMENT | k::BREAK_STATEMENT => {
                self.token(if kind == k::CONTINUE_STATEMENT { k::CONTINUE_KEYWORD } else { k::BREAK_KEYWORD }, self.pos(n), n);
                let label = self.child(n, F::Label);
                if label != 0 {
                    self.space();
                    self.emit(label);
                }
                self.semicolon();
            }
            k::RETURN_STATEMENT | k::THROW_STATEMENT => {
                self.token(if kind == k::RETURN_STATEMENT { k::RETURN_KEYWORD } else { k::THROW_KEYWORD }, self.pos(n), n);
                let expression = self.child(n, F::Expression);
                if expression != 0 {
                    self.space();
                    self.expression(expression);
                }
                self.semicolon();
            }
            k::WITH_STATEMENT | k::SWITCH_STATEMENT => {
                let keyword = if kind == k::WITH_STATEMENT { k::WITH_KEYWORD } else { k::SWITCH_KEYWORD };
                let open = self.token(keyword, self.pos(n), n);
                self.space();
                self.token(k::OPEN_PAREN_TOKEN, open, n);
                let expression = self.child(n, F::Expression);
                self.expression(expression);
                self.token(k::CLOSE_PAREN_TOKEN, self.end(expression), n);
                if kind == k::WITH_STATEMENT {
                    self.embedded_statement(n, self.child(n, F::Statement));
                } else {
                    self.space();
                    self.emit(self.child(n, F::CaseBlock));
                }
            }
            k::LABELED_STATEMENT => {
                let label = self.child(n, F::Label);
                self.emit(label);
                self.token(k::COLON_TOKEN, self.end(label), n);
                self.space();
                self.emit(self.child(n, F::Statement));
            }
            k::TRY_STATEMENT => {
                self.token(k::TRY_KEYWORD, self.pos(n), n);
                self.space();
                let (block, clause, finally) = (self.child(n, F::TryBlock), self.child(n, F::CatchClause), self.child(n, F::FinallyBlock));
                self.emit(block);
                if clause != 0 {
                    self.line_or_space(n);
                    self.emit(clause);
                }
                if finally != 0 {
                    self.line_or_space(n);
                    self.token(k::FINALLY_KEYWORD, self.end(if clause != 0 { clause } else { block }), n);
                    self.space();
                    self.emit(finally);
                }
            }
            k::DEBUGGER_STATEMENT => {
                self.mapped_token(k::DEBUGGER_KEYWORD, self.pos(n), 0);
                self.semicolon();
            }
            k::VARIABLE_DECLARATION => {
                let (name, t) = (self.child(n, F::Name), self.child(n, F::Type));
                self.emit(name);
                self.emit(self.child(n, F::ExclamationToken));
                self.type_annotation(t);
                let after = if t != 0 { self.end(t) } else { self.type_range(name).map_or_else(|| self.end(name), |r| r.1) };
                self.initializer(self.child(n, F::Initializer), after, n);
            }
            k::VARIABLE_DECLARATION_LIST => {
                let node_flags = self.tree.flags(n) & flags::BLOCK_SCOPED;
                if node_flags == flags::CONST | flags::USING {
                    self.keyword("await");
                    self.space();
                    self.keyword("using");
                } else {
                    self.keyword(match node_flags {
                        flags::LET => "let",
                        flags::CONST => "const",
                        flags::USING => "using",
                        _ => "var",
                    });
                }
                self.space();
                let declarations = self.list(n, F::Declarations);
                self.node_list(n, declarations, lf::VARIABLE_DECLARATIONS);
            }
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => {
                self.decorators_and_modifiers(n, false);
                self.keyword("function");
                self.emit(self.child(n, F::AsteriskToken));
                self.space();
                self.emit(self.child(n, F::Name));
                self.signature_and_body(n);
            }
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => self.class(n),
            k::INTERFACE_DECLARATION => {
                self.decorators_and_modifiers(n, false);
                self.keyword("interface");
                self.space();
                self.emit(self.child(n, F::Name));
                self.type_parameters(n);
                let heritage = self.list(n, F::HeritageClauses);
                self.node_list(n, heritage, lf::HERITAGE_CLAUSES);
                self.space();
                self.punctuation("{");
                let members = self.list(n, F::Members);
                self.node_list(n, members, lf::INTERFACE_MEMBERS);
                self.punctuation("}");
            }
            k::TYPE_ALIAS_DECLARATION => {
                self.decorators_and_modifiers(n, false);
                self.keyword("type");
                self.space();
                self.emit(self.child(n, F::Name));
                self.type_parameters(n);
                self.space();
                self.punctuation("=");
                self.space();
                self.emit(self.child(n, F::Type));
                self.semicolon();
            }
            k::ENUM_DECLARATION => {
                self.decorators_and_modifiers(n, false);
                self.keyword("enum");
                self.space();
                self.emit(self.child(n, F::Name));
                self.space();
                self.punctuation("{");
                let members = self.list(n, F::Members);
                self.node_list(n, members, lf::ENUM_MEMBERS);
                self.punctuation("}");
            }
            k::MODULE_DECLARATION => {
                self.decorators_and_modifiers(n, false);
                let node_flags = self.tree.flags(n);
                if node_flags & flags::GLOBAL_AUGMENTATION == 0 {
                    self.keyword(if node_flags & flags::NAMESPACE != 0 { "namespace" } else { "module" });
                    self.space();
                }
                self.emit(self.child(n, F::Name));
                let mut body = self.child(n, F::Body);
                if body == 0 {
                    return self.semicolon();
                }
                while self.kind(body) == k::MODULE_DECLARATION {
                    self.punctuation(".");
                    self.emit(self.child(body, F::Name));
                    body = self.child(body, F::Body);
                }
                self.space();
                self.emit(body);
            }
            k::MODULE_BLOCK => {
                let empty = self.is_empty_block(n);
                self.block_statements(n, empty);
            }
            k::CASE_BLOCK => {
                self.token(k::OPEN_BRACE_TOKEN, self.pos(n), n);
                let clauses = self.list(n, F::Clauses);
                let end = clauses.as_ref().map_or(-1, |l| l.end);
                self.node_list(n, clauses, lf::CASE_BLOCK_CLAUSES);
                self.token_indented(k::CLOSE_BRACE_TOKEN, end, n, true);
            }
            k::NAMESPACE_EXPORT_DECLARATION => {
                let pos = self.token(k::EXPORT_KEYWORD, self.pos(n), n);
                self.space();
                let pos = self.token(k::AS_KEYWORD, pos, n);
                self.space();
                self.token(k::NAMESPACE_KEYWORD, pos, n);
                self.space();
                self.emit(self.child(n, F::Name));
                self.semicolon();
            }
            k::IMPORT_EQUALS_DECLARATION => {
                self.decorators_and_modifiers(n, false);
                self.token(k::IMPORT_KEYWORD, self.after_modifiers_list(n), n);
                self.space();
                if self.tree.node(n).bits & bits::TYPE_ONLY != 0 {
                    self.token(k::TYPE_KEYWORD, self.pos(n), n);
                    self.space();
                }
                let name = self.child(n, F::Name);
                self.emit(name);
                self.space();
                self.token(k::EQUALS_TOKEN, self.end(name), n);
                self.space();
                self.entity_name(self.child(n, F::ModuleReference));
                self.semicolon();
            }
            k::IMPORT_DECLARATION => {
                self.decorators_and_modifiers(n, false);
                self.token(k::IMPORT_KEYWORD, self.after_modifiers_list(n), n);
                self.space();
                let clause = self.child(n, F::ImportClause);
                if clause != 0 {
                    self.emit(clause);
                    self.space();
                    self.token(k::FROM_KEYWORD, self.end(clause), n);
                    self.space();
                }
                self.expression(self.child(n, F::ModuleSpecifier));
                self.leading_space(self.child(n, F::Attributes));
                self.semicolon();
            }
            k::IMPORT_CLAUSE => {
                let phase = self.tree.node(n).aux as u16;
                if phase != 0 {
                    self.token(phase, self.pos(n), n);
                    self.space();
                }
                let (name, bindings) = (self.child(n, F::Name), self.child(n, F::NamedBindings));
                self.emit(name);
                if name != 0 && bindings != 0 {
                    self.token(k::COMMA_TOKEN, self.end(name), n);
                    self.space();
                }
                self.emit(bindings);
            }
            k::NAMESPACE_IMPORT | k::NAMESPACE_EXPORT => {
                let pos = self.token(k::ASTERISK_TOKEN, self.pos(n), n);
                self.space();
                self.token(k::AS_KEYWORD, pos, n);
                self.space();
                self.emit(self.child(n, F::Name));
            }
            k::NAMED_IMPORTS | k::NAMED_EXPORTS => {
                self.punctuation("{");
                let elements = self.list(n, F::Elements);
                self.node_list(n, elements, lf::NAMED_IMPORTS_OR_EXPORTS);
                self.punctuation("}");
            }
            k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER => {
                if self.tree.node(n).bits & bits::TYPE_ONLY != 0 {
                    self.keyword("type");
                    self.space();
                }
                let property = self.child(n, F::PropertyName);
                if property != 0 {
                    self.emit(property);
                    self.space();
                    self.token(k::AS_KEYWORD, self.end(property), n);
                    self.space();
                }
                self.emit(self.child(n, F::Name));
            }
            k::EXPORT_ASSIGNMENT => {
                let next = self.token(k::EXPORT_KEYWORD, self.pos(n), n);
                self.space();
                let equals = self.tree.node(n).bits & bits::EXPORT_EQUALS != 0;
                self.token(if equals { k::EQUALS_TOKEN } else { k::DEFAULT_KEYWORD }, next, n);
                self.space();
                self.expression(self.child(n, F::Expression));
                self.semicolon();
            }
            k::EXPORT_DECLARATION => {
                self.decorators_and_modifiers(n, false);
                let mut next = self.token(k::EXPORT_KEYWORD, self.pos(n), n);
                self.space();
                if self.tree.node(n).bits & bits::TYPE_ONLY != 0 {
                    next = self.token(k::TYPE_KEYWORD, next, n);
                    self.space();
                }
                let clause = self.child(n, F::ExportClause);
                if clause != 0 {
                    self.emit(clause);
                } else {
                    next = self.token(k::ASTERISK_TOKEN, next, n);
                }
                let specifier = self.child(n, F::ModuleSpecifier);
                if specifier != 0 {
                    self.space();
                    let from = if clause != 0 { self.end(clause) } else { next };
                    self.token(k::FROM_KEYWORD, from, n);
                    self.space();
                    self.expression(specifier);
                }
                self.leading_space(self.child(n, F::Attributes));
                self.semicolon();
            }
            k::IMPORT_ATTRIBUTES => {
                self.token(self.tree.node(n).aux as u16, self.pos(n), n);
                self.space();
                let elements = self.list(n, F::Elements);
                self.node_list(n, elements, lf::OBJECT_LITERAL_PROPERTIES);
            }
            k::IMPORT_ATTRIBUTE => {
                self.emit(self.child(n, F::Name));
                self.punctuation(":");
                self.space();
                let value = self.child(n, F::Value);
                if self.emit_flags(value) & ef::NO_LEADING_COMMENTS == 0 {
                    let pos = self.comment_range(value).0;
                    self.trailing_comments_of_position(pos, false, false);
                }
                self.emit(value);
            }
            k::MISSING_DECLARATION => {}
            k::EXTERNAL_MODULE_REFERENCE => {
                self.keyword("require");
                self.punctuation("(");
                self.expression(self.child(n, F::Expression));
                self.punctuation(")");
            }
            k::JSX_TEXT => {
                let text = self.tree.text(n);
                self.writer.write(text);
            }
            k::JSX_OPENING_ELEMENT | k::JSX_OPENING_FRAGMENT => {
                self.punctuation("<");
                if kind == k::JSX_OPENING_ELEMENT {
                    self.entity_name(self.child(n, F::TagName));
                    self.type_arguments(n);
                    let attributes = self.child(n, F::Attributes);
                    if !self.tree.elements(attributes, F::Properties).is_empty() {
                        self.space();
                    }
                    self.emit(attributes);
                }
                self.punctuation(">");
            }
            k::JSX_CLOSING_ELEMENT | k::JSX_CLOSING_FRAGMENT => {
                self.punctuation("</");
                if kind == k::JSX_CLOSING_ELEMENT {
                    self.entity_name(self.child(n, F::TagName));
                }
                self.punctuation(">");
            }
            k::JSX_ATTRIBUTE => {
                self.emit(self.child(n, F::Name));
                let initializer = self.child(n, F::Initializer);
                if initializer != 0 {
                    self.punctuation("=");
                    let hint = if self.kind(initializer) == k::STRING_LITERAL { Hint::JsxAttributeValue } else { Hint::Unspecified };
                    self.pipeline(hint, initializer);
                }
            }
            k::JSX_ATTRIBUTES => {
                let properties = self.list(n, F::Properties);
                self.node_list(n, properties, lf::JSX_ATTRIBUTES);
            }
            k::JSX_SPREAD_ATTRIBUTE => {
                self.punctuation("{...");
                self.expression(self.child(n, F::Expression));
                self.punctuation("}");
            }
            k::JSX_EXPRESSION => self.jsx_expression(n),
            k::JSX_NAMESPACED_NAME => {
                self.emit(self.child(n, F::Namespace));
                self.punctuation(":");
                self.emit(self.child(n, F::Name));
            }
            k::CASE_CLAUSE => {
                self.token(k::CASE_KEYWORD, self.pos(n), n);
                self.space();
                let expression = self.child(n, F::Expression);
                self.expression(expression);
                self.clause_rest(n, self.end(expression));
            }
            k::DEFAULT_CLAUSE => {
                let pos = self.token(k::DEFAULT_KEYWORD, self.pos(n), n);
                self.clause_rest(n, pos);
            }
            k::HERITAGE_CLAUSE => {
                self.space();
                self.keyword(token_to_string(self.tree.node(n).aux as u16));
                self.space();
                let types = self.list(n, F::Types);
                self.node_list(n, types, lf::HERITAGE_CLAUSE_TYPES);
            }
            k::CATCH_CLAUSE => {
                let open = self.token(k::CATCH_KEYWORD, self.pos(n), n);
                self.space();
                let declaration = self.child(n, F::VariableDeclaration);
                if declaration != 0 {
                    self.token(k::OPEN_PAREN_TOKEN, open, n);
                    self.emit(declaration);
                    self.token(k::CLOSE_PAREN_TOKEN, self.end(declaration), n);
                    self.space();
                }
                self.emit(self.child(n, F::Block));
            }
            k::PROPERTY_ASSIGNMENT => {
                self.emit(self.child(n, F::Name));
                self.punctuation(":");
                self.space();
                let initializer = self.child(n, F::Initializer);
                if self.emit_flags(initializer) & ef::NO_LEADING_COMMENTS == 0 {
                    let pos = self.comment_range(initializer).0;
                    self.trailing_comments_of_position(pos, false, false);
                }
                self.expression(initializer);
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                self.emit(self.child(n, F::Name));
                let initializer = self.child(n, F::ObjectAssignmentInitializer);
                if initializer != 0 {
                    self.space();
                    self.punctuation("=");
                    self.space();
                    self.expression(initializer);
                }
            }
            k::SPREAD_ASSIGNMENT | k::SPREAD_ELEMENT => {
                let expression = self.child(n, F::Expression);
                if expression != 0 {
                    self.token(k::DOT_DOT_DOT_TOKEN, self.pos(n), n);
                    self.expression(expression);
                }
            }
            k::ENUM_MEMBER => {
                let name = self.child(n, F::Name);
                self.emit(name);
                self.initializer(self.child(n, F::Initializer), self.end(name), n);
            }
            k::SOURCE_FILE => self.source_file(n),
            k::NOT_EMITTED_STATEMENT | k::NOT_EMITTED_TYPE_ELEMENT => {}
            k::ARRAY_LITERAL_EXPRESSION => {
                let elements = self.list(n, F::Elements);
                let prefer = if self.tree.node(n).bits & bits::MULTI_LINE != 0 { lf::PREFER_NEW_LINE } else { 0 };
                self.expression_list = true;
                self.node_list(n, elements, lf::ARRAY_LITERAL_ELEMENTS | prefer);
            }
            k::OBJECT_LITERAL_EXPRESSION => {
                let indented = self.emit_flags(n) & ef::INDENTED != 0;
                if indented {
                    self.writer.increase_indent();
                }
                let prefer = if self.tree.node(n).bits & bits::MULTI_LINE != 0 { lf::PREFER_NEW_LINE } else { 0 };
                let comma = if self.tree.language_version >= 1 && !self.is_json() { lf::ALLOW_TRAILING_COMMA } else { 0 };
                let properties = self.list(n, F::Properties);
                self.node_list(n, properties, lf::OBJECT_LITERAL_PROPERTIES | comma | prefer);
                if indented {
                    self.writer.decrease_indent();
                }
            }
            k::PROPERTY_ACCESS_EXPRESSION => self.property_access(n),
            k::ELEMENT_ACCESS_EXPRESSION => {
                let expression = self.child(n, F::Expression);
                self.expression(expression);
                self.emit(self.child(n, F::QuestionDotToken));
                self.token(k::OPEN_BRACKET_TOKEN, self.end(expression), n);
                let argument = self.child(n, F::ArgumentExpression);
                self.expression(argument);
                self.token(k::CLOSE_BRACKET_TOKEN, self.end(argument), n);
            }
            k::CALL_EXPRESSION => {
                self.expression(self.child(n, F::Expression));
                self.emit(self.child(n, F::QuestionDotToken));
                self.type_arguments(n);
                let arguments = self.list(n, F::Arguments);
                self.expression_list = true;
                self.node_list(n, arguments, lf::CALL_ARGUMENTS);
            }
            k::NEW_EXPRESSION => {
                self.token(k::NEW_KEYWORD, self.pos(n), n);
                self.space();
                self.expression(self.child(n, F::Expression));
                self.type_arguments(n);
                let arguments = self.list(n, F::Arguments);
                self.expression_list = true;
                self.node_list(n, arguments, lf::NEW_ARGUMENTS);
            }
            k::TAGGED_TEMPLATE_EXPRESSION => {
                self.expression(self.child(n, F::Tag));
                self.type_arguments(n);
                self.space();
                self.expression(self.child(n, F::Template));
            }
            k::TYPE_ASSERTION_EXPRESSION => {
                self.punctuation("<");
                self.emit(self.child(n, F::Type));
                self.punctuation(">");
                self.expression(self.child(n, F::Expression));
            }
            k::PARENTHESIZED_EXPRESSION => {
                let open = self.token(k::OPEN_PAREN_TOKEN, self.pos(n), n);
                let expression = self.child(n, F::Expression);
                self.expression(expression);
                let after = if expression != 0 { self.end(expression) } else { open };
                self.token(k::CLOSE_PAREN_TOKEN, after, n);
            }
            k::ARROW_FUNCTION => {
                self.modifier_list(n);
                self.arrow(n);
            }
            k::DELETE_EXPRESSION | k::TYPE_OF_EXPRESSION | k::VOID_EXPRESSION | k::AWAIT_EXPRESSION => {
                let keyword = match kind {
                    k::DELETE_EXPRESSION => k::DELETE_KEYWORD,
                    k::TYPE_OF_EXPRESSION => k::TYPE_OF_KEYWORD,
                    k::VOID_EXPRESSION => k::VOID_KEYWORD,
                    _ => k::AWAIT_KEYWORD,
                };
                self.token(keyword, self.pos(n), n);
                self.space();
                self.expression(self.child(n, F::Expression));
            }
            k::PREFIX_UNARY_EXPRESSION => {
                let operator = self.tree.node(n).aux as u16;
                self.punctuation(token_to_string(operator));
                let operand = self.child(n, F::Operand);
                if self.kind(operand) == k::PREFIX_UNARY_EXPRESSION {
                    let inner = self.tree.node(operand).aux as u16;
                    if operator == k::PLUS_TOKEN && (inner == k::PLUS_TOKEN || inner == k::PLUS_PLUS_TOKEN)
                        || operator == k::MINUS_TOKEN && (inner == k::MINUS_TOKEN || inner == k::MINUS_MINUS_TOKEN)
                    {
                        self.space();
                    }
                }
                self.expression(operand);
            }
            k::POSTFIX_UNARY_EXPRESSION => {
                self.expression(self.child(n, F::Operand));
                self.punctuation(token_to_string(self.tree.node(n).aux as u16));
            }
            k::BINARY_EXPRESSION => self.binary(n),
            k::CONDITIONAL_EXPRESSION => self.conditional(n),
            k::YIELD_EXPRESSION => {
                self.token(k::YIELD_KEYWORD, self.pos(n), n);
                self.emit(self.child(n, F::AsteriskToken));
                let expression = self.child(n, F::Expression);
                if expression != 0 {
                    self.space();
                    self.expression(expression);
                }
            }
            k::EXPRESSION_WITH_TYPE_ARGUMENTS => {
                self.expression(self.child(n, F::Expression));
                self.type_arguments(n);
            }
            k::AS_EXPRESSION | k::SATISFIES_EXPRESSION => {
                self.expression(self.child(n, F::Expression));
                let t = self.child(n, F::Type);
                if t != 0 {
                    self.space();
                    self.keyword(if kind == k::AS_EXPRESSION { "as" } else { "satisfies" });
                    self.space();
                    self.emit(t);
                }
            }
            k::NON_NULL_EXPRESSION => {
                self.expression(self.child(n, F::Expression));
                self.punctuation("!");
            }
            k::META_PROPERTY => {
                self.mapped_token(self.tree.node(n).aux as u16, self.pos(n), 0);
                self.punctuation(".");
                self.emit(self.child(n, F::Name));
            }
            k::JSX_ELEMENT => {
                self.emit(self.child(n, F::OpeningElement));
                let children = self.list(n, F::Children);
                self.node_list(n, children, lf::JSX_CHILDREN);
                self.emit(self.child(n, F::ClosingElement));
            }
            k::JSX_SELF_CLOSING_ELEMENT => {
                self.punctuation("<");
                self.entity_name(self.child(n, F::TagName));
                self.type_arguments(n);
                self.space();
                self.emit(self.child(n, F::Attributes));
                self.punctuation("/>");
            }
            k::JSX_FRAGMENT => {
                self.emit(self.child(n, F::OpeningFragment));
                let children = self.list(n, F::Children);
                self.node_list(n, children, lf::JSX_CHILDREN);
                self.emit(self.child(n, F::ClosingFragment));
            }
            k::PARTIALLY_EMITTED_EXPRESSION => {
                let expression = self.child(n, F::Expression);
                let emit_flags = self.emit_flags(n);
                if emit_flags & ef::NO_LEADING_COMMENTS == 0 && self.pos(n) != self.pos(expression) {
                    self.trailing_comments_of_position(self.pos(expression), false, false);
                }
                self.expression(expression);
                if emit_flags & ef::NO_TRAILING_COMMENTS == 0 && self.end(n) != self.end(expression) {
                    self.leading_comments_of_position(self.end(expression));
                }
            }
            k::COMMA_LIST_EXPRESSION => {
                let elements = self.list(n, F::Elements);
                self.node_list(n, elements, lf::COMMA_LIST_ELEMENTS);
            }
            _ => {
                // A keyword or punctuation that is a node of its own.
                let text = token_to_string(kind);
                self.writer.write_str(text);
            }
        }
    }

    // ---- literals and names ------------------------------------------------------------------

    fn source_of(&self, n: NodeId) -> &'a [u16] {
        let (pos, end) = self.range(n);
        if pos == end {
            return &[];
        }
        let start = self.skip(pos).min(end);
        &self.text[start as usize..end as usize]
    }

    fn identifier(&mut self, n: NodeId) {
        if !self.synthesized(n) && self.tree.node(n).parent != 0 {
            let text = self.source_of(n);
            self.writer.write(text);
        } else {
            // `idText`: an escaped name that begins with three underscores has one too many.
            let text = self.tree.text(n);
            let text = if text.starts_with(&[95, 95, 95]) { &text[1..] } else { text };
            // A written type stands in a declaration file as one name, with its lines.
            for (i, line) in text.split(|&c| c == 10).enumerate() {
                if i > 0 {
                    self.writer.write_line(false);
                }
                // Positions noted in the line go to the map as they are passed.
                let mut parts = line.split(|&c| c == crate::PLACE_MARK);
                if let Some(first) = parts.next() {
                    self.writer.write(first);
                }
                for part in parts {
                    if let [high, low, rest @ ..] = part {
                        let position = (i64::from(high - 0xE000) << 12) | i64::from(low - 0xE000);
                        self.map_position(position);
                        self.writer.write(rest);
                    }
                }
            }
        }
    }

    fn entity_name(&mut self, n: NodeId) {
        if self.kind(n) == k::IDENTIFIER {
            self.expression(n);
        } else {
            self.emit(n);
        }
    }

    /// `getLiteralTextOfNode`
    fn literal_text(&self, n: NodeId, never_ascii_escape: bool, jsx: bool) -> Vec<u16> {
        let node = self.tree.node(n);
        let kind = node.kind;
        let original = !self.synthesized(n)
            && node.parent != 0
            && match kind {
                k::NUMERIC_LITERAL => node.aux & 26656 == 0 && (node.aux & 512 == 0 || self.options.target >= 8),
                k::BIG_INT_LITERAL => false,
                _ => true,
            };
        if original {
            return self.source_of(n).to_vec();
        }
        let text = self.tree.text(n);
        let raw = never_ascii_escape || self.emit_flags(n) & ef::NO_ASCII_ESCAPING != 0;
        match kind {
            k::STRING_LITERAL => {
                let quote = if self.info(n).is_some_and(|e| e.single_quote) { 39 } else { 34 };
                let escaped = if jsx {
                    escape_jsx_attribute_string(text, quote)
                } else if raw {
                    escape_string(text, quote)
                } else {
                    escape_non_ascii_string(text, quote)
                };
                [vec![quote], escaped, vec![quote]].concat()
            }
            k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE | k::TEMPLATE_TAIL => {
                let body = if node.raw != 0 {
                    self.tree.atoms.get(node.raw).to_vec()
                } else if raw {
                    escape_string(text, 96)
                } else {
                    escape_non_ascii_string(text, 96)
                };
                let (open, close) = match kind {
                    k::NO_SUBSTITUTION_TEMPLATE_LITERAL => ("`", "`"),
                    k::TEMPLATE_HEAD => ("`", "${"),
                    k::TEMPLATE_MIDDLE => ("}", "${"),
                    _ => ("}", "`"),
                };
                [units(open), body, units(close)].concat()
            }
            _ => text.to_vec(),
        }
    }

    fn literal(&mut self, n: NodeId, jsx: bool) {
        let text = self.literal_text(n, self.options.never_ascii_escape, jsx);
        self.writer.write(&text);
    }

    // ---- the longer constructs ---------------------------------------------------------------

    fn modifier_list(&mut self, n: NodeId) -> i64 {
        let modifiers = self.list(n, F::Modifiers);
        let last = modifiers.as_ref().and_then(|l| l.nodes.last().copied());
        self.node_list(n, modifiers, lf::MODIFIERS);
        match last {
            Some(last) if self.end(last) >= 0 => self.end(last),
            _ => self.pos(n),
        }
    }

    fn after_modifiers_list(&self, n: NodeId) -> i64 {
        self.list(n, F::Modifiers).map_or_else(|| self.pos(n), |l| l.end)
    }

    /// `emitDecoratorsAndModifiers`
    fn decorators_and_modifiers(&mut self, n: NodeId, allow_decorators: bool) -> i64 {
        let Some(modifiers) = self.list(n, F::Modifiers).filter(|l| !l.nodes.is_empty()) else {
            return self.pos(n);
        };
        let is_decorator: Vec<bool> = modifiers.nodes.iter().map(|&m| self.kind(m) == k::DECORATOR).collect();
        if is_decorator.iter().all(|&d| !d) {
            return self.modifier_list(n);
        }
        if is_decorator.iter().all(|&d| d) {
            if !allow_decorators {
                return self.pos(n);
            }
            let last = *modifiers.nodes.last().expect("a decorator");
            self.node_list(n, Some(modifiers), lf::DECORATORS);
            return if self.end(last) >= 0 { self.end(last) } else { self.pos(n) };
        }
        // Runs of decorators and of other modifiers, each written as its own list.
        let mut start = 0;
        while start < modifiers.nodes.len() {
            let decorators = is_decorator[start];
            let mut end = start + 1;
            while end < modifiers.nodes.len() && is_decorator[end] == decorators {
                end += 1;
            }
            if !decorators || allow_decorators {
                let range = (
                    if start == 0 { modifiers.pos } else { -1 },
                    if end + 1 == modifiers.nodes.len() { modifiers.end } else { -1 },
                );
                let format = if decorators { lf::DECORATORS } else { lf::MODIFIERS };
                let nodes = modifiers.nodes[start..end].to_vec();
                self.list_items(n, &nodes, format, false, range);
            }
            start = end;
        }
        let last = *modifiers.nodes.last().expect("a modifier");
        if self.end(last) >= 0 { self.end(last) } else { self.pos(n) }
    }

    fn type_annotation(&mut self, t: NodeId) {
        if t != 0 {
            self.punctuation(":");
            self.space();
            self.emit(t);
        }
    }

    fn initializer(&mut self, n: NodeId, after: i64, container: NodeId) {
        if n != 0 {
            self.space();
            self.token(k::EQUALS_TOKEN, after, container);
            self.space();
            self.expression(n);
        }
    }

    fn leading_space(&mut self, n: NodeId) {
        if n != 0 {
            self.space();
            self.emit(n);
        }
    }

    fn type_arguments(&mut self, n: NodeId) {
        let list = self.list(n, F::TypeArguments);
        self.node_list(n, list, lf::TYPE_ARGUMENTS);
    }

    fn type_parameters(&mut self, n: NodeId) {
        let list = self.list(n, F::TypeParameters);
        let comma = if self.kind(n) == k::ARROW_FUNCTION { lf::ALLOW_TRAILING_COMMA } else { 0 };
        self.node_list(n, list, lf::TYPE_PARAMETERS | comma);
    }

    fn parameter(&mut self, n: NodeId) {
        self.decorators_and_modifiers(n, true);
        let (name, question, t) = (self.child(n, F::Name), self.child(n, F::QuestionToken), self.child(n, F::Type));
        self.emit(self.child(n, F::DotDotDotToken));
        self.emit(name);
        self.emit(question);
        if name == 0 && self.kind(self.tree.node(n).parent) == k::JS_DOC_FUNCTION_TYPE {
            self.emit(t);
        } else {
            self.type_annotation(t);
        }
        let after = if t != 0 {
            self.end(t)
        } else if question != 0 {
            self.end(question)
        } else if name != 0 {
            self.end(name)
        } else if let Some(modifiers) = self.list(n, F::Modifiers) {
            modifiers.end
        } else {
            self.pos(n)
        };
        self.initializer(self.child(n, F::Initializer), after, n);
    }

    fn signature_head(&mut self, n: NodeId) {
        self.type_parameters(n);
        let parameters = self.list(n, F::Parameters);
        self.node_list(n, parameters, lf::PARAMETERS);
        self.type_annotation(self.child(n, F::Type));
    }

    fn signature_head_and_empty_body(&mut self, n: NodeId) {
        let indented = self.emit_flags(n) & ef::INDENTED != 0;
        if indented {
            self.writer.increase_indent();
        }
        self.signature_head(n);
        self.semicolon();
        if indented {
            self.writer.decrease_indent();
        }
    }

    fn signature_and_body(&mut self, n: NodeId) {
        let indented = self.emit_flags(n) & ef::INDENTED != 0;
        if indented {
            self.writer.increase_indent();
        }
        self.signature_head(n);
        let body = self.child(n, F::Body);
        if body != 0 {
            self.block_function_body(body);
        } else {
            self.semicolon();
        }
        if indented {
            self.writer.decrease_indent();
        }
    }

    /// Whether an arrow function's parameter is written without parentheses.
    fn simple_arrow_head(&self, n: NodeId, parameters: &List) -> bool {
        let [parameter] = parameters.nodes[..] else { return false };
        self.pos(parameter) == self.pos(n)
            && self.child(n, F::Type) == 0
            && self.tree.elements(n, F::Modifiers).is_empty()
            && self.tree.elements(n, F::TypeParameters).is_empty()
            && self.tree.elements(parameter, F::Modifiers).is_empty()
            && self.child(parameter, F::DotDotDotToken) == 0
            && self.child(parameter, F::QuestionToken) == 0
            && self.child(parameter, F::Type) == 0
            && self.child(parameter, F::Initializer) == 0
            && self.kind(self.child(parameter, F::Name)) == k::IDENTIFIER
    }

    fn arrow(&mut self, n: NodeId) {
        let indented = self.emit_flags(n) & ef::INDENTED != 0;
        if indented {
            self.writer.increase_indent();
        }
        self.type_parameters(n);
        let parameters = self.list(n, F::Parameters);
        let simple = parameters.as_ref().is_some_and(|p| self.simple_arrow_head(n, p));
        let format = if simple { lf::PARAMETERS & !lf::PARENTHESIS } else { lf::PARAMETERS };
        self.node_list(n, parameters, format);
        self.type_annotation(self.child(n, F::Type));
        self.space();
        self.emit(self.child(n, F::EqualsGreaterThanToken));
        let body = self.child(n, F::Body);
        if self.is_block(body) {
            self.block_function_body(body);
        } else {
            self.space();
            self.expression(body);
        }
        if indented {
            self.writer.decrease_indent();
        }
    }

    fn function_type(&mut self, n: NodeId) {
        let indented = self.emit_flags(n) & ef::INDENTED != 0;
        if indented {
            self.writer.increase_indent();
        }
        self.type_parameters(n);
        let parameters = self.list(n, F::Parameters);
        self.node_list(n, parameters, lf::PARAMETERS);
        self.space();
        self.punctuation("=>");
        self.space();
        self.emit(self.child(n, F::Type));
        if indented {
            self.writer.decrease_indent();
        }
    }

    fn mapped_type(&mut self, n: NodeId) {
        let single = self.emit_flags(n) & ef::SINGLE_LINE != 0;
        self.punctuation("{");
        if single {
            self.space();
        } else {
            self.line();
            self.writer.increase_indent();
        }
        let readonly = self.child(n, F::ReadonlyToken);
        if readonly != 0 {
            self.emit(readonly);
            if self.kind(readonly) != k::READONLY_KEYWORD {
                self.keyword("readonly");
            }
            self.space();
        }
        self.punctuation("[");
        self.pipeline(Hint::MappedTypeParameter, self.child(n, F::TypeParameter));
        let name_type = self.child(n, F::NameType);
        if name_type != 0 {
            self.space();
            self.keyword("as");
            self.space();
            self.emit(name_type);
        }
        self.punctuation("]");
        let question = self.child(n, F::QuestionToken);
        if question != 0 {
            self.emit(question);
            if self.kind(question) != k::QUESTION_TOKEN {
                self.punctuation("?");
            }
        }
        self.punctuation(":");
        self.space();
        self.emit(self.child(n, F::Type));
        self.semicolon();
        if single {
            self.space();
        } else {
            self.line();
            self.writer.decrease_indent();
        }
        let members = self.list(n, F::Members);
        self.node_list(n, members, lf::PRESERVE_LINES);
        self.punctuation("}");
    }

    fn import_type_attributes(&mut self, n: NodeId) {
        self.punctuation("{");
        self.space();
        self.keyword(if self.tree.node(n).aux as u16 == k::ASSERT_KEYWORD { "assert" } else { "with" });
        self.punctuation(":");
        self.space();
        let elements = self.list(n, F::Elements);
        self.node_list(n, elements, lf::OBJECT_LITERAL_PROPERTIES);
        self.space();
        self.punctuation("}");
    }

    fn is_empty_block(&self, n: NodeId) -> bool {
        self.tree.elements(n, F::Statements).is_empty() && self.end_on_same_line_as_start(self.range(n), self.range(n))
    }

    fn block_statements(&mut self, n: NodeId, single_line: bool) {
        self.token(k::OPEN_BRACE_TOKEN, self.pos(n), n);
        let format = if single_line || self.emit_flags(n) & ef::SINGLE_LINE != 0 {
            lf::SINGLE_LINE_BLOCK_STATEMENTS
        } else {
            lf::MULTI_LINE_BLOCK_STATEMENTS
        };
        let statements = self.list(n, F::Statements);
        let end = statements.as_ref().map_or(-1, |l| l.end);
        self.node_list(n, statements, format);
        self.token_indented(k::CLOSE_BRACE_TOKEN, end, n, format & lf::MULTI_LINE != 0);
    }

    fn body_on_single_line(&self, body: NodeId) -> bool {
        if self.emit_flags(body) & ef::SINGLE_LINE != 0 {
            return true;
        }
        if self.tree.node(body).bits & bits::MULTI_LINE != 0 {
            return false;
        }
        if !self.synthesized(body) && !self.single_line(self.range(body)) {
            return false;
        }
        let statements = self.elements(body, F::Statements);
        let list = self.list(body, F::Statements);
        let end = list.as_ref().map_or(-1, |l| l.end);
        if self.leading_line_count(body, statements.first().copied(), lf::PRESERVE_LINES) != 0
            || self.closing_line_count(body, statements.last().copied(), lf::PRESERVE_LINES, end) != 0
        {
            return false;
        }
        statements.windows(2).all(|pair| self.separating_line_count(pair[0], pair[1], lf::PRESERVE_LINES) == 0)
    }

    fn block_function_body(&mut self, body: NodeId) {
        self.space();
        self.punctuation("{");
        self.writer.increase_indent();
        let single = self.body_on_single_line(body);
        let statements = self.list(body, F::Statements);
        let range = statements.as_ref().map_or((-1, -1), |l| (l.pos, l.end));
        self.with_detached_comments(body, range, |p| p.function_body_statements(body, single));
        self.writer.decrease_indent();
        let end = range.1;
        // `writeToken`: no comments of its own.
        self.mapped_token(k::CLOSE_BRACE_TOKEN, end, body);
    }

    fn function_body_statements(&mut self, body: NodeId, single: bool) {
        let statements = self.list(body, F::Statements);
        let mut offset = 0;
        if let Some(list) = &statements {
            while offset < list.nodes.len() && self.is_prologue(list.nodes[offset]) {
                self.line();
                self.emit(list.nodes[offset]);
                offset += 1;
            }
        }
        let helper = self.block_helpers.and_then(|h| h.get(&body));
        if let Some(helper) = helper {
            for line in helper.split('\n').filter(|l| !l.is_empty()) {
                self.writer.write_line(false);
                self.writer.write(&units(line));
            }
        }
        if offset == 0 && single && helper.is_none() {
            self.writer.decrease_indent();
            self.node_list(body, statements, lf::SINGLE_LINE_FUNCTION_BODY);
            self.writer.increase_indent();
        } else {
            self.node_list_from(body, statements, lf::MULTI_LINE_FUNCTION_BODY, offset);
        }
    }

    fn class(&mut self, n: NodeId) {
        let pos = self.decorators_and_modifiers(n, true);
        self.token(k::CLASS_KEYWORD, pos, n);
        let name = self.child(n, F::Name);
        if name != 0 {
            self.space();
            self.emit(name);
        }
        let indented = self.emit_flags(n) & ef::INDENTED != 0;
        if indented {
            self.writer.increase_indent();
        }
        self.type_parameters(n);
        let heritage = self.list(n, F::HeritageClauses);
        self.node_list(n, heritage, 0);
        self.space();
        self.punctuation("{");
        let members = self.list(n, F::Members);
        self.node_list(n, members, lf::CLASS_MEMBERS);
        self.punctuation("}");
        if indented {
            self.writer.decrease_indent();
        }
    }

    fn line_or_space(&mut self, parent: NodeId) {
        if self.emit_flags(parent) & ef::SINGLE_LINE != 0 {
            self.space();
        } else {
            self.line();
        }
    }

    fn embedded_statement(&mut self, parent: NodeId, n: NodeId) {
        if self.is_block(n) || self.emit_flags(parent) & ef::SINGLE_LINE != 0 {
            self.space();
            self.emit(n);
        } else {
            self.line();
            self.writer.increase_indent();
            if self.kind(n) == k::EMPTY_STATEMENT {
                self.pipeline(Hint::EmbeddedStatement, n);
            } else {
                self.emit(n);
            }
            self.writer.decrease_indent();
        }
    }

    fn if_statement(&mut self, n: NodeId) {
        let open = self.token(k::IF_KEYWORD, self.pos(n), n);
        self.space();
        self.token(k::OPEN_PAREN_TOKEN, open, n);
        let expression = self.child(n, F::Expression);
        self.expression(expression);
        self.token(k::CLOSE_PAREN_TOKEN, self.end(expression), n);
        let then = self.child(n, F::ThenStatement);
        self.embedded_statement(n, then);
        let otherwise = self.child(n, F::ElseStatement);
        if otherwise != 0 {
            self.line_or_space(n);
            self.token(k::ELSE_KEYWORD, self.end(then), n);
            if self.kind(otherwise) == k::IF_STATEMENT {
                self.space();
                self.emit(otherwise);
            } else {
                self.embedded_statement(n, otherwise);
            }
        }
    }

    fn while_clause(&mut self, n: NodeId, start: i64) {
        let open = self.token(k::WHILE_KEYWORD, start, n);
        self.space();
        self.token(k::OPEN_PAREN_TOKEN, open, n);
        let expression = self.child(n, F::Expression);
        self.expression(expression);
        self.token(k::CLOSE_PAREN_TOKEN, self.end(expression), n);
    }

    fn for_binding(&mut self, n: NodeId) {
        if n != 0 {
            if self.kind(n) == k::VARIABLE_DECLARATION_LIST {
                self.emit(n);
            } else {
                self.expression(n);
            }
        }
    }

    fn for_statement(&mut self, n: NodeId) {
        let open = self.token(k::FOR_KEYWORD, self.pos(n), n);
        self.space();
        let mut pos = self.token(k::OPEN_PAREN_TOKEN, open, n);
        let (initializer, condition, incrementor) = (self.child(n, F::Initializer), self.child(n, F::Condition), self.child(n, F::Incrementor));
        self.for_binding(initializer);
        pos = self.token(k::SEMICOLON_TOKEN, if initializer != 0 { self.end(initializer) } else { pos }, n);
        if condition != 0 {
            self.space();
            self.expression(condition);
        }
        pos = self.token(k::SEMICOLON_TOKEN, if condition != 0 { self.end(condition) } else { pos }, n);
        if incrementor != 0 {
            self.space();
            self.expression(incrementor);
        }
        self.token(k::CLOSE_PAREN_TOKEN, if incrementor != 0 { self.end(incrementor) } else { pos }, n);
        self.embedded_statement(n, self.child(n, F::Statement));
    }

    fn clause_rest(&mut self, n: NodeId, colon: i64) {
        let statements = self.list(n, F::Statements);
        let single = statements.as_ref().is_some_and(|l| {
            l.nodes.len() == 1
                && (self.synthesized(n) || self.synthesized(l.nodes[0]) || self.starts_on_same_line(self.range(n), self.range(l.nodes[0])))
        });
        let mut format = lf::CASE_CLAUSE_STATEMENTS;
        if single {
            self.mapped_token(k::COLON_TOKEN, colon, n);
            self.space();
            format &= !(lf::MULTI_LINE | lf::INDENTED);
        } else {
            self.token(k::COLON_TOKEN, colon, n);
        }
        self.node_list(n, statements, format);
    }

    fn jsx_expression(&mut self, n: NodeId) {
        let expression = self.child(n, F::Expression);
        let pos = self.pos(n);
        let commented = !self.comments_disabled && !self.synthesized(n) && {
            let at = (pos + 1).max(0) as usize;
            !trailing_comment_ranges(self.text, at).is_empty() || !leading_comment_ranges(self.text, at).is_empty()
        };
        if expression == 0 && !commented {
            return;
        }
        let multiline = !self.synthesized(n) && self.line_of(pos) != self.line_of(self.end(n));
        if multiline {
            self.writer.increase_indent();
        }
        let open_end = self.token(k::OPEN_BRACE_TOKEN, pos, n);
        self.emit(self.child(n, F::DotDotDotToken));
        self.expression(expression);
        let after = if expression != 0 { self.end(expression) } else { open_end };
        self.token(k::CLOSE_BRACE_TOKEN, after, n);
        if multiline {
            self.writer.decrease_indent();
        }
    }

    fn lines_between_ranges(&self, parent: NodeId, a: (i64, i64), b: (i64, i64), b_new_line: bool) -> i64 {
        if self.emit_flags(parent) & ef::NO_INDENTATION != 0 {
            return 0;
        }
        if b_new_line {
            return 1;
        }
        if !self.synthesized(parent) && a.0 >= 0 && a.1 >= 0 && b.0 >= 0 && b.1 >= 0 {
            return i64::from(!self.end_on_same_line_as_start(a, b));
        }
        0
    }

    fn lines_between_nodes(&self, parent: NodeId, a: NodeId, b: NodeId) -> i64 {
        let skip = |mut n: NodeId| {
            while self.kind(n) == k::PARENTHESIZED_EXPRESSION && self.synthesized(n) {
                n = self.child(n, F::Expression);
            }
            n
        };
        let (a, b) = (skip(a), skip(b));
        self.lines_between_ranges(skip(parent), self.range(a), self.range(b), self.starts_on_new_line(b) == Some(true))
    }

    /// `writeLinesAndIndent`
    fn lines_and_indent(&mut self, count: i64, space_if_not: bool) {
        if count != 0 {
            self.writer.increase_indent();
            self.lines(count);
        } else if space_if_not {
            self.space();
        }
    }

    fn decrease_if(&mut self, a: i64, b: i64) {
        if a != 0 {
            self.writer.decrease_indent();
        }
        if b != 0 {
            self.writer.decrease_indent();
        }
    }

    fn may_need_dot_dot(&self, mut expression: NodeId) -> bool {
        while self.kind(expression) == k::PARTIALLY_EMITTED_EXPRESSION {
            expression = self.child(expression, F::Expression);
        }
        if self.kind(expression) != k::NUMERIC_LITERAL {
            return false;
        }
        let text = self.literal_text(expression, true, false);
        self.tree.node(expression).aux & 448 == 0 && !text.iter().any(|&c| c == 46 || c == 69 || c == 101)
    }

    fn property_access(&mut self, n: NodeId) {
        let expression = self.child(n, F::Expression);
        self.expression(expression);
        let (question_dot, name) = (self.child(n, F::QuestionDotToken), self.child(n, F::Name));
        // The dot has no node of its own: it stands from the expression's end to the name.
        let dot = if question_dot != 0 { self.range(question_dot) } else { (self.end(expression), self.pos(name)) };
        let before = self.lines_between_ranges(n, self.range(expression), dot, false);
        let after = self.lines_between_ranges(n, dot, self.range(name), self.starts_on_new_line(name) == Some(true));
        self.lines_and_indent(before, false);
        if question_dot == 0
            && self.may_need_dot_dot(expression)
            && !self.writer.has_trailing_comment()
            && !self.writer.has_trailing_whitespace()
        {
            self.punctuation(".");
        }
        if question_dot != 0 {
            self.emit(question_dot);
        } else {
            self.token(k::DOT_TOKEN, self.end(expression), n);
        }
        self.lines_and_indent(after, false);
        self.emit(name);
        self.decrease_if(before, after);
    }

    fn binary(&mut self, n: NodeId) {
        let (left, operator, right) = (self.child(n, F::Left), self.child(n, F::OperatorToken), self.child(n, F::Right));
        let before = self.lines_between_nodes(n, left, operator);
        let after = self.lines_between_nodes(n, operator, right);
        self.expression(left);
        let token = self.kind(operator);
        self.lines_and_indent(before, token != k::COMMA_TOKEN);
        self.leading_comments_of_position(self.pos(operator));
        self.writer.write_str(token_to_string(token));
        self.trailing_comments_of_position(self.end(operator), true, false);
        self.lines_and_indent(after, true);
        self.expression(right);
        self.decrease_if(before, after);
    }

    fn conditional(&mut self, n: NodeId) {
        let (condition, question, when_true) = (self.child(n, F::Condition), self.child(n, F::QuestionToken), self.child(n, F::WhenTrue));
        let (colon, when_false) = (self.child(n, F::ColonToken), self.child(n, F::WhenFalse));
        let before_question = self.lines_between_nodes(n, condition, question);
        let after_question = self.lines_between_nodes(n, question, when_true);
        let before_colon = self.lines_between_nodes(n, when_true, colon);
        let after_colon = self.lines_between_nodes(n, colon, when_false);
        self.expression(condition);
        self.lines_and_indent(before_question, true);
        self.emit(question);
        self.lines_and_indent(after_question, true);
        self.expression(when_true);
        self.decrease_if(before_question, after_question);
        self.lines_and_indent(before_colon, true);
        self.emit(colon);
        self.lines_and_indent(after_colon, true);
        self.expression(when_false);
        self.decrease_if(before_colon, after_colon);
    }

    fn source_file(&mut self, n: NodeId) {
        self.line();
        let statements = self.list(n, F::Statements);
        let first = statements.as_ref().and_then(|l| l.nodes.first().copied());
        let detached = first.is_none_or(|f| !self.is_prologue(f) || self.synthesized(f));
        let range = statements.as_ref().map_or((-1, -1), |l| (l.pos, l.end));
        if detached {
            self.with_detached_comments(n, range, |p| p.source_file_statements(n));
        } else {
            self.source_file_statements(n);
        }
    }

    fn source_file_statements(&mut self, n: NodeId) {
        let statements = self.list(n, F::Statements);
        let index = statements
            .as_ref()
            .map_or(0, |l| l.nodes.iter().position(|&s| !self.is_prologue(s)).unwrap_or(l.nodes.len()));
        for helper in self.helpers {
            for line in helper.split('\n').filter(|l| !l.is_empty()) {
                self.writer.write_line(false);
                self.writer.write(&units(line));
            }
        }
        if self.tree.is_declaration_file {
            self.triple_slash_directives();
        }
        self.node_list_from(n, statements, lf::MULTI_LINE, index);
    }

    fn triple_slash_directives(&mut self) {
        let tree = self.tree;
        let comment = |p: &mut Self, text: &[u16]| {
            p.writer.write_comment(text);
            p.writer.write_line(false);
        };
        if tree.has_no_default_lib {
            comment(self, &units("/// <reference no-default-lib=\"true\"/>"));
        }
        if let Some(name) = &tree.module_name {
            comment(self, &[units("/// <amd-module name=\""), name.clone(), units("\" />")].concat());
        }
        for dep in &tree.amd_dependencies {
            let path = dep.path.clone().unwrap_or_default();
            let text = match &dep.name {
                Some(name) => [units("/// <amd-dependency name=\""), name.clone(), units("\" path=\""), path, units("\" />")].concat(),
                None => [units("/// <amd-dependency path=\""), path, units("\" />")].concat(),
            };
            comment(self, &text);
        }
        for line in reference_lines(&tree.referenced_files, &tree.type_reference_directives, &tree.lib_reference_directives) {
            comment(self, &line);
        }
    }

    // ---- lists -------------------------------------------------------------------------------

    fn node_list(&mut self, parent: NodeId, list: Option<List>, format: u32) {
        self.node_list_from(parent, list, format, 0);
    }

    /// `emitNodeList`
    fn node_list_from(&mut self, parent: NodeId, list: Option<List>, mut format: u32, start: usize) {
        if self.emit_flags(parent) & ef::MULTI_LINE != 0 {
            format |= lf::PREFER_NEW_LINE;
        }
        if list.is_none() && format & lf::OPTIONAL_IF_UNDEFINED != 0 {
            return;
        }
        let empty = list.as_ref().is_none_or(|l| start >= l.nodes.len());
        if empty && format & lf::OPTIONAL_IF_EMPTY != 0 {
            return;
        }
        let (open, close) = match format & lf::BRACKETS_MASK {
            lf::BRACES => ("{", "}"),
            lf::PARENTHESIS => ("(", ")"),
            lf::ANGLE_BRACKETS => ("<", ">"),
            lf::SQUARE_BRACKETS => ("[", "]"),
            _ => ("", ""),
        };
        if format & lf::BRACKETS_MASK != 0 {
            self.punctuation(open);
            if let (true, Some(list)) = (empty, &list) {
                self.trailing_comments_of_position(list.pos, true, false);
            }
        }
        if empty {
            if format & lf::MULTI_LINE != 0 {
                self.line();
            } else if format & lf::SPACE_BETWEEN_BRACES != 0 && format & lf::NO_SPACE_IF_EMPTY == 0 {
                self.space();
            }
        } else if let Some(list) = &list {
            self.list_items(parent, &list.nodes[start..], format, list.trailing_comma, (list.pos, list.end));
        }
        if format & lf::BRACKETS_MASK != 0 {
            if let (true, Some(list)) = (empty, &list) {
                self.leading_comments_of_position(list.end);
            }
            self.punctuation(close);
        }
    }

    /// `emitNodeListItems`
    fn list_items(&mut self, parent: NodeId, nodes: &[NodeId], format: u32, trailing_comma: bool, range: (i64, i64)) {
        let expressions = std::mem::take(&mut self.expression_list);
        let may_emit_intervening = format & lf::NO_INTERVENING_COMMENTS == 0;
        let mut intervening = may_emit_intervening;
        let leading = self.leading_line_count(parent, nodes.first().copied(), format);
        if leading != 0 {
            self.lines(leading);
            intervening = false;
        } else if format & lf::SPACE_BETWEEN_BRACES != 0 {
            self.space();
        }
        if format & lf::INDENTED != 0 {
            self.writer.increase_indent();
        }
        let delimiter = format & lf::DELIMITERS_MASK;
        let mut previous = 0;
        for &child in nodes {
            let mut decrease = false;
            if format & lf::ASTERISK_DELIMITED != 0 {
                self.line();
                self.delimiter(format);
            } else if previous != 0 {
                if delimiter != 0 && self.end(previous) != self.end(parent) && self.emit_flags(previous) & ef::NO_TRAILING_COMMENTS == 0 {
                    self.leading_comments_of_position(self.end(previous));
                }
                self.delimiter(format);
                let separating = self.separating_line_count(previous, child, format);
                if separating > 0 {
                    if format & (lf::LINES_MASK | lf::INDENTED) == 0 {
                        self.writer.increase_indent();
                        decrease = true;
                    }
                    if intervening && delimiter != 0 && self.pos(child) >= 0 {
                        let pos = self.comment_range(child).0;
                        self.trailing_comments_of_position(pos, format & lf::SPACE_BETWEEN_SIBLINGS != 0, true);
                    }
                    self.lines(separating);
                    intervening = false;
                } else if format & lf::SPACE_BETWEEN_SIBLINGS != 0 {
                    self.space();
                }
            }
            if intervening {
                let pos = self.comment_range(child).0;
                self.trailing_comments_of_position(pos, false, false);
            } else {
                intervening = may_emit_intervening;
            }
            self.next_list_element_pos = self.pos(child);
            if expressions {
                self.expression(child);
            } else {
                self.emit(child);
            }
            if decrease {
                self.writer.decrease_indent();
            }
            previous = child;
        }
        let skip_trailing = self.comments_disabled || previous != 0 && self.emit_flags(previous) & ef::NO_TRAILING_COMMENTS != 0;
        let comma = trailing_comma && format & lf::ALLOW_TRAILING_COMMA != 0 && format & lf::COMMA_DELIMITED != 0;
        if comma {
            if previous != 0 && !skip_trailing {
                self.token(k::COMMA_TOKEN, self.end(previous), previous);
            } else {
                self.punctuation(",");
            }
        }
        if previous != 0 && self.end(parent) != self.end(previous) && delimiter != 0 && !skip_trailing {
            self.leading_comments_of_position(if comma && range.1 > 0 { range.1 } else { self.end(previous) });
        }
        if format & lf::INDENTED != 0 {
            self.writer.decrease_indent();
        }
        let closing = self.closing_line_count(parent, nodes.last().copied(), format, range.1);
        if closing != 0 {
            self.lines(closing);
        } else if format & (lf::SPACE_AFTER_LIST | lf::SPACE_BETWEEN_BRACES) != 0 {
            self.space();
        }
    }

    fn delimiter(&mut self, format: u32) {
        match format & lf::DELIMITERS_MASK {
            lf::COMMA_DELIMITED => self.punctuation(","),
            lf::BAR_DELIMITED => {
                self.space();
                self.punctuation("|");
            }
            lf::ASTERISK_DELIMITED => {
                self.space();
                self.punctuation("*");
                self.space();
            }
            lf::AMPERSAND_DELIMITED => {
                self.space();
                self.punctuation("&");
            }
            _ => {}
        }
    }

    fn synthesized_starts_on_new_line(&self, n: NodeId, format: u32) -> bool {
        let preferred = format & lf::PREFER_NEW_LINE != 0;
        if self.synthesized(n) { self.starts_on_new_line(n).unwrap_or(preferred) } else { preferred }
    }

    fn leading_line_count(&self, parent: NodeId, first: Option<NodeId>, format: u32) -> i64 {
        if format & lf::PRESERVE_LINES != 0 {
            if format & lf::PREFER_NEW_LINE != 0 {
                return 1;
            }
            let Some(first) = first else { return i64::from(!self.single_line(self.range(parent))) };
            if self.pos(first) == self.next_list_element_pos || self.kind(first) == k::JSX_TEXT {
                return 0;
            }
            let first_parent = self.tree.node(first).parent;
            if !self.synthesized(parent) && !self.synthesized(first) && (first_parent == 0 || self.original(first_parent) == self.original(parent)) {
                return i64::from(!self.starts_on_same_line(self.range(parent), self.range(first)));
            }
            if self.synthesized_starts_on_new_line(first, format) {
                return 1;
            }
        }
        i64::from(format & lf::MULTI_LINE != 0)
    }

    fn separating_line_count(&self, previous: NodeId, next: NodeId, format: u32) -> i64 {
        if format & lf::PRESERVE_LINES != 0 {
            if self.kind(next) == k::JSX_TEXT {
                return 0;
            }
            if !self.synthesized(previous) && !self.synthesized(next) {
                let (a, b) = (self.original(previous), self.original(next));
                if self.tree.node(a).parent != 0 && self.tree.node(a).parent == self.tree.node(b).parent {
                    return i64::from(!self.end_on_same_line_as_start(self.range(previous), self.range(next)));
                }
                return i64::from(format & lf::PREFER_NEW_LINE != 0);
            }
            if self.synthesized_starts_on_new_line(previous, format) || self.synthesized_starts_on_new_line(next, format) {
                return 1;
            }
        } else if self.starts_on_new_line(next) == Some(true) {
            return 1;
        }
        i64::from(format & lf::MULTI_LINE != 0)
    }

    fn closing_line_count(&self, parent: NodeId, last: Option<NodeId>, format: u32, _children_end: i64) -> i64 {
        if format & lf::PRESERVE_LINES != 0 {
            if format & lf::PREFER_NEW_LINE != 0 {
                return 1;
            }
            let Some(last) = last else { return i64::from(!self.single_line(self.range(parent))) };
            let last_parent = self.tree.node(last).parent;
            if !self.synthesized(parent) && !self.synthesized(last) && (last_parent == 0 || last_parent == parent) {
                return i64::from(!self.same_line(self.end(parent), self.end(last)));
            }
            if self.synthesized_starts_on_new_line(last, format) {
                return 1;
            }
        }
        i64::from(format & lf::MULTI_LINE != 0 && format & lf::NO_TRAILING_NEW_LINE == 0)
    }

    // ---- comments ----------------------------------------------------------------------------

    /// `hasTrailingNewLine` of `iterateCommentRanges`: a block comment that trails never has it,
    /// since the walk stops at the line's end before marking it.
    fn has_trailing_new_line(&self, range: &CommentRange, trailing: bool) -> bool {
        if trailing && range.kind == k::MULTI_LINE_COMMENT_TRIVIA {
            return false;
        }
        let mut at = range.end;
        while at < self.text.len() && is_blank(self.text[at]) && !is_break(self.text[at]) {
            at += 1;
        }
        at < self.text.len() && is_break(self.text[at])
    }

    fn leading_comments_of_node(&mut self, n: NodeId, emit_flags: u32, (pos, end): (i64, i64)) {
        self.has_written_comment = false;
        let jsx_text = self.kind(n) == k::JSX_TEXT;
        let skip_leading = pos < 0 || emit_flags & ef::NO_LEADING_COMMENTS != 0 || jsx_text;
        let skip_trailing = end < 0 || emit_flags & ef::NO_TRAILING_COMMENTS != 0 || jsx_text;
        if (pos > 0 || end > 0) && pos != end {
            if !skip_leading {
                self.leading_comments(pos, self.kind(n) != k::NOT_EMITTED_STATEMENT);
            }
            if !skip_leading || pos >= 0 && emit_flags & ef::NO_LEADING_COMMENTS != 0 {
                self.container_pos = pos;
            }
            if !skip_trailing || end >= 0 && emit_flags & ef::NO_TRAILING_COMMENTS != 0 {
                self.container_end = end;
                if self.kind(n) == k::VARIABLE_DECLARATION_LIST {
                    self.declaration_list_container_end = end;
                }
            }
        }
    }

    fn trailing_comments_of_node(&mut self, n: NodeId, emit_flags: u32, (pos, end): (i64, i64), saved: (i64, i64, i64)) {
        let skip = end < 0 || emit_flags & ef::NO_TRAILING_COMMENTS != 0 || self.kind(n) == k::JSX_TEXT;
        if (pos > 0 || end > 0) && pos != end {
            (self.container_pos, self.container_end, self.declaration_list_container_end) = saved;
            if !skip && self.kind(n) != k::NOT_EMITTED_STATEMENT {
                self.trailing_comments(end);
            }
        }
    }

    /// `shouldWriteComment`
    fn should_write_comment(&self, pos: usize) -> bool {
        let at = |i: usize| self.text.get(pos + i).copied().unwrap_or(0);
        let block = at(0) == u16::from(b'/') && at(1) == u16::from(b'*');
        !self.options.declaration_file
            || block && (at(2) == u16::from(b'*') && at(3) != u16::from(b'/') || at(2) == u16::from(b'!'))
    }

    fn is_triple_slash(&self, range: &CommentRange) -> bool {
        let text = String::from_utf16_lossy(&self.text[range.pos..range.end]);
        let Some(rest) = text.strip_prefix("///") else { return false };
        let rest = rest.trim_start();
        let Some(tag) = rest.strip_prefix('<') else { return false };
        (tag.starts_with("reference") || tag.starts_with("amd-")) && rest.trim_end().ends_with("/>")
    }

    fn leading_comments(&mut self, pos: i64, is_emitted: bool) {
        self.has_written_comment = false;
        if pos < 0 {
            return;
        }
        // Which comments: all, all but `///` directives, or only those.
        let filter = if is_emitted {
            if pos == 0 && self.tree.is_declaration_file { Some(false) } else { None }
        } else if pos == 0 {
            Some(true)
        } else {
            return;
        };
        if self.container_pos != -1 && pos == self.container_pos {
            return;
        }
        let mut from = pos;
        if let Some(&(node_pos, detached_end)) = self.detached.last() {
            if node_pos == pos {
                from = detached_end as i64;
                self.detached.pop();
            }
        }
        for range in leading_comment_ranges(self.text, from as usize) {
            if filter.is_some_and(|want| self.is_triple_slash(&range) != want) || !self.should_write_comment(range.pos) {
                continue;
            }
            if !self.has_written_comment {
                if from != range.pos as i64 && self.line_of(from) != self.line_of(range.pos as i64) {
                    self.line();
                }
                self.has_written_comment = true;
            }
            self.write_comment_range(range.pos, range.end);
            if self.has_trailing_new_line(&range, false) {
                self.line();
            } else if range.kind == k::MULTI_LINE_COMMENT_TRIVIA {
                self.space();
            }
        }
    }

    fn leading_comments_of_position(&mut self, pos: i64) {
        if !self.comments_disabled && pos != -1 {
            self.leading_comments(pos, true);
        }
    }

    fn trailing_ranges(&self, end: i64) -> Vec<CommentRange> {
        if end < 0 || self.container_end != -1 && (end == self.container_end || end == self.declaration_list_container_end) {
            return Vec::new();
        }
        trailing_comment_ranges(self.text, end as usize)
    }

    fn trailing_comments(&mut self, pos: i64) {
        for range in self.trailing_ranges(pos) {
            if !self.should_write_comment(range.pos) {
                continue;
            }
            if !self.writer.is_at_start_of_line() {
                self.space();
            }
            self.write_comment_range(range.pos, range.end);
            if self.has_trailing_new_line(&range, true) {
                self.line();
            }
        }
    }

    fn trailing_comments_of_position(&mut self, pos: i64, prefix_space: bool, no_new_line: bool) {
        if self.comments_disabled {
            return;
        }
        if prefix_space {
            return self.trailing_comments(pos);
        }
        for range in self.trailing_ranges(pos) {
            self.write_comment_range(range.pos, range.end);
            if no_new_line {
                if range.kind == k::SINGLE_LINE_COMMENT_TRIVIA {
                    self.line();
                }
            } else if self.has_trailing_new_line(&range, true) {
                self.line();
            } else {
                self.space();
            }
        }
    }

    fn indent_columns(&self, from: usize, to: usize) -> i64 {
        let mut columns = 0;
        let mut at = from;
        while at < to.min(self.text.len()) && is_blank(self.text[at]) && !is_break(self.text[at]) {
            columns += if self.text[at] == 9 { INDENT_SIZE as i64 - columns % INDENT_SIZE as i64 } else { 1 };
            at += 1;
        }
        columns
    }

    /// `writeCommentRange`
    fn write_comment_range(&mut self, start: usize, end: usize) {
        self.map_position(start as i64);
        self.write_comment_lines(start, end);
        self.map_position(end as i64);
    }

    fn write_comment_lines(&mut self, start: usize, end: usize) {
        let text = self.text;
        if text.get(start + 1) != Some(&u16::from(b'*')) {
            self.writer.write_comment(&text[start..end]);
            return;
        }
        let first_line = self.line_of(start as i64) as usize;
        let mut first_indent = None;
        let mut pos = start;
        let mut line = first_line;
        while pos < end {
            let next = self.line_starts.get(line + 1).copied().unwrap_or(text.len() + 1);
            if pos != start {
                let first = *first_indent.get_or_insert_with(|| self.indent_columns(self.line_starts[first_line], start));
                let spaces = (self.writer.indent() * INDENT_SIZE) as i64 - first + self.indent_columns(pos, next);
                self.writer.raw_write(&vec![32u16; spaces.max(0) as usize]);
            }
            let to = end.min(next - 1);
            let line_text = &text[pos.min(to)..to];
            let from = line_text.iter().position(|&c| !is_blank(c)).unwrap_or(line_text.len());
            let until = line_text.iter().rposition(|&c| !is_blank(c)).map_or(from, |i| i + 1);
            if from < until {
                self.writer.write_comment(&line_text[from..until]);
                if to != end {
                    self.line();
                }
            } else {
                let new_line = units(if self.options.crlf { "\r\n" } else { "\n" });
                self.writer.raw_write(&new_line);
            }
            pos = next;
            line += 1;
        }
    }

    /// `emitDetachedComments`: comments at the top of a body with a blank line after them.
    fn detached_comments(&mut self, pos: i64) {
        if pos < 0 {
            return;
        }
        let mut comments = leading_comment_ranges(self.text, pos as usize);
        if self.options.remove_comments {
            comments.retain(|c| pos == 0 && self.text.get(c.pos + 1) == Some(&42) && self.text.get(c.pos + 2) == Some(&33));
        }
        let mut detached: Vec<CommentRange> = Vec::new();
        for &comment in &comments {
            if let Some(last) = detached.last() {
                if self.line_of(comment.pos as i64) >= self.line_of(last.end as i64) + 2 {
                    break;
                }
            }
            detached.push(comment);
        }
        let Some(last) = detached.last().copied() else { return };
        if self.line_of(self.skip(pos)) < self.line_of(last.end as i64) + 2 {
            return;
        }
        if pos != comments[0].pos as i64 && self.line_of(pos) != self.line_of(comments[0].pos as i64) {
            self.line();
        }
        let mut separate = false;
        for comment in &detached {
            if separate {
                self.space();
                separate = false;
            }
            if self.should_write_comment(comment.pos) {
                self.write_comment_range(comment.pos, comment.end);
            }
            if self.has_trailing_new_line(comment, false) {
                self.line();
            } else {
                separate = true;
            }
        }
        if separate {
            self.space();
        }
        self.detached.push((pos, last.end));
    }

    fn with_detached_comments(&mut self, n: NodeId, (pos, end): (i64, i64), body: impl FnOnce(&mut Self)) {
        let emit_flags = self.emit_flags(n);
        if pos >= 0 && emit_flags & ef::NO_LEADING_COMMENTS == 0 {
            self.detached_comments(pos);
        }
        let skip_trailing = self.comments_disabled || end < 0 || emit_flags & ef::NO_TRAILING_COMMENTS != 0;
        if emit_flags & ef::NO_NESTED_COMMENTS != 0 && !self.comments_disabled {
            self.comments_disabled = true;
            body(self);
            self.comments_disabled = false;
        } else {
            body(self);
        }
        if !skip_trailing {
            self.leading_comments(end, true);
            if self.has_written_comment && !self.writer.is_at_start_of_line() {
                self.line();
            }
        }
    }
}

/// The reference comments of a declaration file.
pub fn reference_lines(paths: &[FileReference], types: &[FileReference], libs: &[FileReference]) -> Vec<Vec<u16>> {
    let mut lines = Vec::new();
    for (what, directives) in [("path", paths), ("types", types), ("lib", libs)] {
        for directive in directives {
            let mode = match directive.resolution_mode {
                Some(99) => "resolution-mode=\"import\" ",
                Some(_) => "resolution-mode=\"require\" ",
                None => "",
            };
            let preserve = if directive.preserve { "preserve=\"true\" " } else { "" };
            let mut line = units(&format!("/// <reference {what}=\""));
            line.extend_from_slice(&directive.file_name);
            line.extend(units(&format!("\" {mode}{preserve}/>")));
            lines.push(line);
        }
    }
    lines
}
