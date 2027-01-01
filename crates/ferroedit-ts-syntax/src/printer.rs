//! What TypeScript's printer writes for a parsed node, as its change tracker uses it
//! (`preserveSourceNewlines`): the source's tokens and comments, with line breaks kept only
//! between the elements of some lists and around a few constructs. Indentation is left to the
//! formatter.

use std::collections::HashMap;

use crate::ast::{NodeId, Tree, LIST_BIT};
use crate::kind as k;
use crate::scanner::Scanner;
use crate::schema::F;
use crate::utilities::token_pos_of_node;

/// Text written in place of a node.
pub type Replacements = HashMap<NodeId, Vec<u16>>;

struct Printer<'a> {
    tree: &'a Tree,
    text: &'a [u16],
    replacements: &'a Replacements,
    out: Vec<u16>,
    /// The last token written, or 0 at the start.
    previous: u16,
    /// Line breaks to write before the next token.
    breaks: usize,
    /// Whether the next token is written against the last one.
    tight: bool,
    /// Whether comments on their own lines are being left out.
    closing: bool,
}

/// The node written on one line or many, without indentation.
pub fn print_node(tree: &Tree, text: &[u16], node: NodeId, replacements: &Replacements) -> Vec<u16> {
    let mut printer = Printer { tree, text, replacements, out: Vec::new(), previous: 0, breaks: 0, tight: false, closing: false };
    printer.node(node);
    printer.out
}

fn is_break(c: u16) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}

/// The list's elements have the source's line breaks between them: `getContainingNodeArray`.
fn keeps_separating_breaks(parent: u16, field: F) -> bool {
    match field {
        F::Parameters | F::TypeParameters | F::HeritageClauses | F::Members | F::Elements | F::Properties | F::Statements
        | F::Clauses => !matches!(parent, k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN),
        F::Types => matches!(parent, k::UNION_TYPE | k::INTERSECTION_TYPE),
        F::Arguments | F::TypeArguments => matches!(parent, k::CALL_EXPRESSION | k::NEW_EXPRESSION),
        F::Modifiers => true,
        _ => false,
    }
}

fn keeps_trailing_comma(parent: u16) -> bool {
    matches!(
        parent,
        k::OBJECT_LITERAL_EXPRESSION
            | k::ARRAY_LITERAL_EXPRESSION
            | k::OBJECT_BINDING_PATTERN
            | k::ARRAY_BINDING_PATTERN
            | k::NAMED_IMPORTS
            | k::NAMED_EXPORTS
    )
}

/// The columns that the white space at the start of a line takes.
fn indentation(line: &[u16]) -> usize {
    line.iter().take_while(|&&c| matches!(c, 9 | 32)).fold(0, |n, &c| if c == 9 { n + 4 - n % 4 } else { n + 1 })
}

/// A node whose block is a function's body.
fn is_function(kind: u16) -> bool {
    matches!(
        kind,
        k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
            | k::METHOD_DECLARATION
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
    )
}

/// Statements and members that the printer ends with `;`.
fn takes_semicolon(kind: u16, parent: u16) -> bool {
    match kind {
        k::EXPRESSION_STATEMENT | k::VARIABLE_STATEMENT | k::RETURN_STATEMENT | k::THROW_STATEMENT | k::BREAK_STATEMENT
        | k::CONTINUE_STATEMENT | k::DO_STATEMENT | k::DEBUGGER_STATEMENT | k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION
        | k::EXPORT_DECLARATION | k::EXPORT_ASSIGNMENT | k::TYPE_ALIAS_DECLARATION | k::PROPERTY_DECLARATION
        | k::PROPERTY_SIGNATURE => true,
        k::METHOD_SIGNATURE | k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE | k::INDEX_SIGNATURE => {
            matches!(parent, k::INTERFACE_DECLARATION | k::TYPE_LITERAL | k::CLASS_DECLARATION | k::CLASS_EXPRESSION)
        }
        _ => false,
    }
}

/// One token, or one stretch of trivia, between two nodes.
struct Piece {
    kind: u16,
    start: usize,
    end: usize,
}

impl<'a> Printer<'a> {
    fn start_of(&self, node: NodeId) -> usize {
        token_pos_of_node(self.tree, self.text, node)
    }

    fn lines(&self, from: usize, to: usize) -> usize {
        let mut count = 0;
        let mut i = from;
        while i < to.min(self.text.len()) {
            if is_break(self.text[i]) {
                count += 1;
                if self.text[i] == 13 && self.text.get(i + 1) == Some(&10) {
                    i += 1;
                }
            }
            i += 1;
        }
        count
    }

    /// The first position from `from` that is not white space.
    fn next_written(&self, mut from: usize) -> usize {
        while from < self.text.len() && (is_break(self.text[from]) || matches!(self.text[from], 9 | 11 | 12 | 32 | 0xa0 | 0xfeff)) {
            from += 1;
        }
        from
    }

    fn pieces(&self, from: usize, to: usize) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut scanner = Scanner::new(self.text, self.tree.language_version, false);
        scanner.skip_trivia = false;
        scanner.reset_token_state(from);
        while scanner.pos < to {
            let kind = scanner.scan();
            if kind == k::END_OF_FILE_TOKEN {
                break;
            }
            pieces.push(Piece { kind, start: scanner.token_start, end: scanner.pos });
        }
        pieces
    }

    /// Whether the printer writes no space between two tokens.
    fn joined(&self, previous: u16, next: u16, parent: u16) -> bool {
        if previous == 0 {
            return true;
        }
        if matches!(
            next,
            k::COMMA_TOKEN | k::SEMICOLON_TOKEN | k::CLOSE_PAREN_TOKEN | k::CLOSE_BRACKET_TOKEN | k::DOT_TOKEN | k::QUESTION_DOT_TOKEN
        ) {
            return true;
        }
        if matches!(previous, k::OPEN_PAREN_TOKEN | k::OPEN_BRACKET_TOKEN | k::DOT_TOKEN | k::QUESTION_DOT_TOKEN | k::DOT_DOT_DOT_TOKEN | k::AT_TOKEN)
        {
            return true;
        }
        if previous == k::OPEN_BRACE_TOKEN && next == k::CLOSE_BRACE_TOKEN && parent != k::BLOCK {
            return true;
        }
        if next == k::ASTERISK_TOKEN && matches!(previous, k::FUNCTION_KEYWORD | k::YIELD_KEYWORD)
            || previous == k::ASTERISK_TOKEN && parent == k::METHOD_DECLARATION
        {
            return true;
        }
        if parent == k::PREFIX_UNARY_EXPRESSION
            && matches!(
                previous,
                k::EXCLAMATION_TOKEN | k::TILDE_TOKEN | k::MINUS_TOKEN | k::PLUS_TOKEN | k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN
            )
        {
            return true;
        }
        match next {
            k::COLON_TOKEN => parent != k::CONDITIONAL_EXPRESSION,
            k::QUESTION_TOKEN => parent != k::CONDITIONAL_EXPRESSION && parent != k::CONDITIONAL_TYPE,
            k::EXCLAMATION_TOKEN => matches!(parent, k::NON_NULL_EXPRESSION | k::PROPERTY_DECLARATION | k::VARIABLE_DECLARATION),
            k::OPEN_PAREN_TOKEN => {
                matches!(
                    parent,
                    k::CALL_EXPRESSION
                        | k::NEW_EXPRESSION
                        | k::METHOD_DECLARATION
                        | k::METHOD_SIGNATURE
                        | k::CONSTRUCTOR
                        | k::GET_ACCESSOR
                        | k::SET_ACCESSOR
                        | k::FUNCTION_DECLARATION
                ) && !matches!(previous, k::NEW_KEYWORD | k::ASYNC_KEYWORD | k::FUNCTION_KEYWORD)
                    || previous == k::IMPORT_KEYWORD
                    || previous == k::SUPER_KEYWORD
            }
            k::OPEN_BRACKET_TOKEN => matches!(parent, k::ELEMENT_ACCESS_EXPRESSION | k::ARRAY_TYPE | k::INDEXED_ACCESS_TYPE),
            k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN => parent == k::POSTFIX_UNARY_EXPRESSION,
            k::LESS_THAN_TOKEN => parent != k::BINARY_EXPRESSION,
            k::GREATER_THAN_TOKEN => parent != k::BINARY_EXPRESSION,
            _ => previous == k::LESS_THAN_TOKEN && parent != k::BINARY_EXPRESSION,
        }
    }

    fn separate(&mut self, next: u16, parent: u16) {
        if self.breaks > 0 {
            for _ in 0..self.breaks {
                self.out.push(10);
            }
        } else if !self.tight && !self.out.is_empty() && !self.joined(self.previous, next, parent) {
            self.out.push(32);
        }
        self.breaks = 0;
        self.tight = false;
    }

    fn write(&mut self, kind: u16, text: &[u16], parent: u16) {
        self.separate(kind, parent);
        self.out.extend_from_slice(text);
        self.previous = kind;
    }

    fn token(&mut self, text: &str, kind: u16) {
        self.out.extend(text.encode_utf16());
        self.previous = kind;
    }

    /// `writeCommentRange`: the lines after the first keep their indentation from the first's.
    fn comment(&mut self, from: usize, to: usize) {
        let text = self.text;
        let mut line = from;
        while line > 0 && !is_break(text[line - 1]) {
            line -= 1;
        }
        let first = indentation(&text[line..from]);
        for (i, part) in text[from..to].split(|&c| c == 10).enumerate() {
            if i == 0 {
                self.out.extend_from_slice(part);
                continue;
            }
            self.out.push(10);
            let written = part.iter().position(|&c| !matches!(c, 9 | 32)).unwrap_or(part.len());
            let columns = indentation(&part[..written]).saturating_sub(first);
            self.out.extend(std::iter::repeat_n(32u16, columns));
            self.out.extend_from_slice(&part[written..]);
        }
    }

    /// The tokens and comments of a stretch that holds no node. `hint` line breaks go before
    /// the first token that is not a comma, or the first comment on a line of its own.
    fn gap(&mut self, from: usize, to: usize, parent: u16, skip_commas: bool, mut hint: usize) {
        let mut last_end = from;
        let mut comma_dropped = false;
        for piece in self.pieces(from, to) {
            match piece.kind {
                k::WHITESPACE_TRIVIA | k::NEW_LINE_TRIVIA => continue,
                k::SINGLE_LINE_COMMENT_TRIVIA | k::MULTI_LINE_COMMENT_TRIVIA => {
                    let own_line = self.lines(last_end, piece.start) > 0;
                    // The printer has no node for a comment after a comma it leaves out, and a
                    // rebuilt node has none for a comment before its end.
                    if comma_dropped && !own_line || own_line && std::mem::take(&mut self.closing) {
                        self.closing = own_line;
                        continue;
                    }
                    if own_line {
                        self.breaks = self.breaks.max(1).max(std::mem::take(&mut hint));
                    }
                    if self.breaks > 0 {
                        for _ in 0..self.breaks {
                            self.out.push(10);
                        }
                        self.breaks = 0;
                    } else if !self.out.is_empty() {
                        self.out.push(32);
                    }
                    self.comment(piece.start, piece.end);
                    let after = self.next_written(piece.end);
                    if piece.kind == k::SINGLE_LINE_COMMENT_TRIVIA || self.lines(piece.end, after) > 0 {
                        self.breaks = 1;
                        self.tight = false;
                    } else {
                        self.out.push(32);
                        self.tight = true;
                    }
                }
                k::COMMA_TOKEN if skip_commas => comma_dropped = true,
                kind => {
                    if kind != k::COMMA_TOKEN {
                        self.breaks = self.breaks.max(std::mem::take(&mut hint));
                    }
                    let text = self.text;
                    self.write(kind, &text[piece.start..piece.end], parent);
                }
            }
            last_end = piece.end;
        }
        self.breaks = self.breaks.max(hint);
    }

    /// What closes a list whose last element was `last`: whether a trailing comma is dropped,
    /// and the line breaks before the closing token.
    fn close_list(&self, parent: u16, slot: u32, last: NodeId, limit: usize) -> (bool, usize) {
        let comma = self.tree.list_of(slot).has_trailing_comma;
        let last_end = self.tree.node(last).end as usize;
        let drop = comma && !keeps_trailing_comma(parent);
        let after = self.next_written(last_end);
        let from = if comma && self.text.get(after) == Some(&u16::from(b',')) { after + 1 } else { last_end };
        let close = crate::chars::skip_trivia(self.text, from);
        let closes = close < limit && self.text.get(close).is_some_and(|&c| "}])>".encode_utf16().any(|b| b == c));
        // A rebuilt node's list ends at its last element, short of a trailing comma.
        let rebuilt = !self.replacements.is_empty()
            && comma
            && !matches!(parent, k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION);
        (drop, if closes && !rebuilt { self.effective_lines(from, close) } else { 0 })
    }

    /// `getEffectiveLines`: to the first comment, or to the token where none begins a line.
    fn effective_lines(&self, from: usize, token: usize) -> usize {
        match self.lines(from, self.next_written(from)) {
            0 => self.lines(from, token),
            n => n,
        }
    }

    /// Where the token before a list's first element ends.
    fn opening_end(&self, from: usize, to: usize) -> usize {
        self.pieces(from, to)
            .iter()
            .filter(|p| {
                !matches!(p.kind, k::WHITESPACE_TRIVIA | k::NEW_LINE_TRIVIA | k::SINGLE_LINE_COMMENT_TRIVIA | k::MULTI_LINE_COMMENT_TRIVIA)
            })
            .last()
            .map_or(from, |p| p.end)
    }

    /// Line breaks that constructs other than lists keep before a child, or before the keyword
    /// or dot in front of it.
    fn construct_breaks(&self, kind: u16, id: NodeId, child: NodeId, previous: Option<NodeId>) -> usize {
        let child_start = self.start_of(child);
        if kind == k::PARENTHESIZED_EXPRESSION {
            return self.lines(self.start_of(id) + 1, child_start).min(1);
        }
        let embeds = matches!(
            kind,
            k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::WHILE_STATEMENT | k::WITH_STATEMENT | k::IF_STATEMENT
        );
        let Some(previous) = previous else {
            if embeds && child == self.tree.child(id, F::Statement) && self.tree.kind(child) != k::BLOCK {
                let mut before = child_start;
                while before > 0 && (is_break(self.text[before - 1]) || matches!(self.text[before - 1], 9 | 32)) {
                    before -= 1;
                }
                return self.lines(before, child_start).min(1);
            }
            return 0;
        };
        let previous_end = self.tree.node(previous).end as usize;
        let to_first = || self.lines(previous_end, self.next_written(previous_end));
        // `getEffectiveLines`: to the comment that comes next or, when that is on the same
        // line, to what follows it. Blank lines are kept.
        let effective = || match self.lines(previous_end, self.next_written(previous_end)) {
            0 => self.lines(previous_end, child_start),
            lines => lines,
        };
        let between = || self.lines(previous_end, child_start);
        let to_child = || self.lines(previous_end, child_start).min(1);
        let is_block = self.tree.kind(child) == k::BLOCK;
        match kind {
            k::BINARY_EXPRESSION | k::CONDITIONAL_EXPRESSION => effective(),
            k::PROPERTY_ACCESS_EXPRESSION if child == self.tree.child(id, F::QuestionDotToken) => effective(),
            k::PROPERTY_ACCESS_EXPRESSION if child == self.tree.child(id, F::Name) => to_first(),
            k::IF_STATEMENT if child == self.tree.child(id, F::ElseStatement) => between(),
            k::IF_STATEMENT if child == self.tree.child(id, F::ThenStatement) && !is_block => to_child(),
            k::TRY_STATEMENT if child != self.tree.child(id, F::TryBlock) => between(),
            k::DO_STATEMENT if child != self.tree.child(id, F::Statement) => between(),
            k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::WHILE_STATEMENT | k::WITH_STATEMENT | k::LABELED_STATEMENT
                if child == self.tree.child(id, F::Statement) && !is_block =>
            {
                to_child()
            }
            _ => 0,
        }
    }

    fn node(&mut self, id: NodeId) {
        let node = self.tree.node(id);
        let (kind, end) = (node.kind, node.end as usize);
        let start = self.start_of(id);
        if let Some(text) = self.replacements.get(&id) {
            let text = text.clone();
            self.write(k::IDENTIFIER, &text, kind);
            return;
        }
        let raw = matches!(
            kind,
            k::IDENTIFIER
                | k::PRIVATE_IDENTIFIER
                | k::STRING_LITERAL
                | k::NUMERIC_LITERAL
                | k::BIG_INT_LITERAL
                | k::REGULAR_EXPRESSION_LITERAL
                | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
                | k::TEMPLATE_HEAD
                | k::TEMPLATE_MIDDLE
                | k::TEMPLATE_TAIL
                | k::JSX_ELEMENT
                | k::JSX_SELF_CLOSING_ELEMENT
                | k::JSX_FRAGMENT
                | k::JSX_TEXT
        );
        // A keyword or punctuation that is a node of its own, such as an operator.
        let parent = self.tree.kind(self.tree.node(id).parent);
        if kind < k::QUALIFIED_NAME && kind > k::END_OF_FILE_TOKEN && !raw {
            let text = self.text;
            self.write(kind, &text[start..end], parent);
            return;
        }
        if raw {
            let text = self.text;
            // A template's middle and end are written against the expression before.
            if matches!(kind, k::TEMPLATE_MIDDLE | k::TEMPLATE_TAIL) {
                self.breaks = 0;
                self.tight = true;
            }
            let token = if matches!(kind, k::IDENTIFIER | k::PRIVATE_IDENTIFIER) { k::IDENTIFIER } else { k::STRING_LITERAL };
            self.write(token, &text[start..end], parent);
            if matches!(kind, k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE) {
                self.tight = true;
            }
            return;
        }

        // The children in source order, each with the list that holds it.
        let tree = self.tree;
        let fields = crate::schema::slots(kind);
        let mut children: Vec<(NodeId, Option<(F, u32)>)> = Vec::new();
        for (&field, &value) in fields.iter().zip(tree.slot_values(id)) {
            if value == 0 {
                continue;
            }
            if value & LIST_BIT == 0 {
                children.push((value, None));
            } else {
                children.extend(tree.list_of(value).nodes.iter().map(|&n| (n, Some((field, value)))));
            }
        }
        children.retain(|&(c, _)| tree.node(c).end > tree.node(c).pos);
        children.sort_by_key(|&(c, _)| tree.node(c).pos);

        let multi_line = matches!(kind, k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION)
            && self.tree.node(id).bits & crate::ast::bits::MULTI_LINE != 0;
        // `preserveSourceNewlines` puts no space inside a block's braces or between its
        // statements on one line, except in a function's body that is all on one line.
        let against = matches!(kind, k::BLOCK | k::MODULE_BLOCK) && !children.is_empty() && !(is_function(parent) && self.lines(start, end) == 0);
        let mut cursor = start;
        let mut previous: Option<(NodeId, Option<(F, u32)>)> = None;
        for &(child, list) in &children {
            let child_start = self.start_of(child);
            let child_pos = tree.node(child).pos as usize;
            if child_start < cursor {
                continue;
            }
            let same_list = list.is_some() && previous.is_some_and(|(_, l)| l == list);
            let (mut drop_commas, mut hint) = (false, 0);
            if let Some((previous_child, Some((_, slot)))) = previous {
                if !same_list {
                    (drop_commas, hint) = self.close_list(kind, slot, previous_child, child_start);
                }
            }
            // Line breaks that go before the child itself.
            let mut before_child = 0;
            let placed = !self.replacements.contains_key(&child) && previous.is_none_or(|(p, _)| !self.replacements.contains_key(&p));
            match list {
                Some(_) if !same_list && self.replacements.contains_key(&child) => before_child = usize::from(multi_line),
                Some((field, _)) if same_list => {
                    let previous_end = previous.map_or(start, |(c, _)| tree.node(c).end as usize);
                    if !placed {
                        before_child = usize::from(multi_line);
                        hint = before_child;
                    } else if keeps_separating_breaks(kind, field) {
                        let written = self.next_written(child_pos.max(previous_end));
                        before_child = self.lines(previous_end, written);
                        if before_child == 0 && written < child_start {
                            // A comment ends the line.
                            before_child = self.lines(written, child_start).min(1);
                        }
                        hint = before_child;
                    }
                }
                Some(_) => {
                    let open = self.opening_end(cursor, child_start);
                    before_child = if multi_line { 1 } else { self.effective_lines(open, child_start) };
                    if previous.is_some_and(|(p, l)| l.is_some_and(|(f, _)| f == F::Modifiers) && tree.kind(p) == k::DECORATOR) {
                        before_child = 1;
                    }
                }
                None => {
                    let breaks = self.construct_breaks(kind, id, child, previous.map(|(c, _)| c));
                    let in_front = matches!(
                        kind,
                        k::BINARY_EXPRESSION
                            | k::CONDITIONAL_EXPRESSION
                            | k::PROPERTY_ACCESS_EXPRESSION
                            | k::IF_STATEMENT
                            | k::TRY_STATEMENT
                            | k::DO_STATEMENT
                    );
                    if in_front {
                        hint = hint.max(breaks);
                    } else {
                        before_child = breaks;
                    }
                }
            }
            let written = self.next_written(cursor.max(child_pos));
            // Kept blank lines come before the first comment on its own line.
            self.gap(cursor, child_start, kind, drop_commas, hint);
            if written >= child_start || !same_list {
                self.breaks = self.breaks.max(before_child);
            }
            self.tight |= against && list.is_some_and(|(field, _)| field == F::Statements);
            self.node(child);
            cursor = tree.node(child).end as usize;
            previous = Some((child, list));
        }
        let (mut drop_commas, mut hint) = (false, 0);
        if let Some((last, Some((_, slot)))) = previous {
            (drop_commas, hint) = self.close_list(kind, slot, last, end);
            if multi_line {
                hint = 1;
            }
        }
        if kind == k::PARENTHESIZED_EXPRESSION {
            if let Some((last, _)) = previous {
                let last_end = tree.node(last).end as usize;
                hint = self.lines(last_end, self.next_written(last_end)).min(1);
            }
        }
        if children.is_empty()
            && matches!(kind, k::BLOCK | k::MODULE_BLOCK | k::CASE_BLOCK | k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION)
        {
            if let Some(open) = self.pieces(cursor, end).iter().find(|p| p.kind == k::OPEN_BRACE_TOKEN) {
                if self.lines(open.end, end) > 0 {
                    hint = 1;
                    // The break goes before the closing brace.
                    self.closing = !self.replacements.is_empty();
                    self.gap(cursor, end - 1, kind, false, 0);
                    cursor = end - 1;
                }
            }
        }
        self.closing = !self.replacements.is_empty();
        self.tight |= against;
        self.gap(cursor, end, kind, drop_commas, hint);
        self.closing = false;
        if takes_semicolon(kind, self.tree.kind(self.tree.node(id).parent)) {
            match self.out.last() {
                Some(&c) if c == u16::from(b';') => {}
                Some(&c) if c == u16::from(b',') => {
                    *self.out.last_mut().expect("a comma") = u16::from(b';');
                    self.previous = k::SEMICOLON_TOKEN;
                }
                _ => self.token(";", k::SEMICOLON_TOKEN),
            }
        }
    }
}
