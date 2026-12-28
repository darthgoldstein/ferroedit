//! `getDocumentHighlights` over the file the editor shows: `documentHighlights.ts`. A name is
//! highlighted by its references; a keyword by the keywords that go with it.

use ferroedit_ts_syntax::chars;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::references::{is_modifier_kind, Loc};
use super::signature_help::is_type_node_kind;
use super::Checker;
use crate::generated::flags::modifier_flags as mf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    pub start: u32,
    pub length: u32,
    /// `"reference"`, `"writtenReference"` or `"none"`.
    pub kind: &'static str,
}

impl<'p> Checker<'p> {
    pub fn highlights_at(&mut self, file: usize, position: usize) -> Vec<Highlight> {
        self.semantic_diagnostics(file);
        let Some(location) = self.location_at(file, position) else { return Vec::new() };
        let node = location.node;
        let parent = self.parent_of_loc(location);
        // The two tags of an element.
        if parent.is_some()
            && (self.kind(parent) == k::JSX_CLOSING_ELEMENT
                || self.kind(parent) == k::JSX_OPENING_ELEMENT && location.keyword.is_none() && self.child(parent, F::TagName) == node)
        {
            let element = self.parent(parent);
            let tags = [self.child(element, F::OpeningElement), self.child(element, F::ClosingElement)];
            return tags
                .into_iter()
                .map(|tag| {
                    let name = self.child(tag, F::TagName);
                    self.highlight_of_node(name)
                })
                .collect();
        }
        match self.highlighted_references(location, file) {
            Some(references) => references
                .into_iter()
                .filter(|r| r.file_name == self.program.files[file].file_name)
                .map(|r| Highlight { start: r.start, length: r.length, kind: if r.write { "writtenReference" } else { "reference" } })
                .collect(),
            None => self.keyword_highlights(location),
        }
    }

    fn start_of(&self, node: Node) -> u32 {
        u::token_pos_of_node(self.tree(node), self.source(node), node.id) as u32
    }

    fn highlight_of_node(&mut self, node: Node) -> Highlight {
        let start = self.start_of(node);
        Highlight { start, length: self.end(node) - start, kind: "none" }
    }

    /// The keyword `word` that begins at or after `from`, where one does.
    fn keyword_at(&self, node: Node, from: u32, word: &str) -> Option<Highlight> {
        let source = self.source(node);
        let start = chars::skip_trivia(source, from as usize);
        let found = word.encode_utf16().enumerate().all(|(i, c)| source.get(start + i) == Some(&c));
        found.then(|| Highlight { start: start as u32, length: word.len() as u32, kind: "none" })
    }

    /// A node's first token, where it is one of these keywords.
    fn first_keyword(&self, node: Node, words: &[&str]) -> Option<Highlight> {
        words.iter().find_map(|word| self.keyword_at(node, self.pos(node), word))
    }

    /// Where a declaration's keyword may begin: after its modifiers.
    fn after_modifiers(&self, node: Node) -> u32 {
        let modifiers = self.elements(node, F::Modifiers);
        modifiers.last().map_or(self.pos(node), |&m| self.end(m))
    }

    fn keyword_highlights(&mut self, location: Loc) -> Vec<Highlight> {
        let node = location.node;
        let keyword = location.keyword.unwrap_or_else(|| self.kind(node));
        let parent = self.parent_of_loc(location);
        if parent.is_none() {
            return Vec::new();
        }
        let parent_kind = self.kind(parent);
        match keyword {
            k::IF_KEYWORD | k::ELSE_KEYWORD if parent_kind == k::IF_STATEMENT => self.if_else_highlights(parent),
            k::RETURN_KEYWORD if parent_kind == k::RETURN_STATEMENT => self.return_highlights(parent),
            k::THROW_KEYWORD if parent_kind == k::THROW_STATEMENT => self.throw_highlights(parent),
            k::TRY_KEYWORD | k::CATCH_KEYWORD | k::FINALLY_KEYWORD => {
                let statement = if keyword == k::CATCH_KEYWORD { self.parent(parent) } else { parent };
                if statement.is_some() && self.kind(statement) == k::TRY_STATEMENT {
                    self.try_highlights(statement)
                } else {
                    Vec::new()
                }
            }
            k::SWITCH_KEYWORD if parent_kind == k::SWITCH_STATEMENT => self.switch_highlights(parent),
            k::CASE_KEYWORD | k::DEFAULT_KEYWORD => {
                if matches!(parent_kind, k::DEFAULT_CLAUSE | k::CASE_CLAUSE) {
                    let statement = self.parent(self.parent(parent));
                    if statement.is_some() && self.kind(statement) == k::SWITCH_STATEMENT {
                        return self.switch_highlights(statement);
                    }
                }
                Vec::new()
            }
            k::BREAK_KEYWORD | k::CONTINUE_KEYWORD if matches!(parent_kind, k::BREAK_STATEMENT | k::CONTINUE_STATEMENT) => {
                match self.break_owner(parent) {
                    Some(owner) if self.kind(owner) == k::SWITCH_STATEMENT => self.switch_highlights(owner),
                    Some(owner) if is_iteration(self.kind(owner)) => self.loop_highlights(owner),
                    _ => Vec::new(),
                }
            }
            k::FOR_KEYWORD | k::WHILE_KEYWORD | k::DO_KEYWORD => {
                let mut statement = parent;
                while self.kind(statement) == k::LABELED_STATEMENT {
                    statement = self.child(statement, F::Statement);
                }
                if is_iteration(self.kind(statement)) {
                    self.loop_highlights(parent)
                } else {
                    Vec::new()
                }
            }
            k::CONSTRUCTOR_KEYWORD => {
                if parent_kind == k::CONSTRUCTOR {
                    self.declaration_keyword_highlights(parent, &[k::CONSTRUCTOR], &["constructor"])
                } else {
                    Vec::new()
                }
            }
            k::GET_KEYWORD | k::SET_KEYWORD => {
                if matches!(parent_kind, k::GET_ACCESSOR | k::SET_ACCESSOR) {
                    self.declaration_keyword_highlights(parent, &[k::GET_ACCESSOR, k::SET_ACCESSOR], &["get", "set"])
                } else {
                    Vec::new()
                }
            }
            k::AWAIT_KEYWORD if parent_kind == k::AWAIT_EXPRESSION => self.async_highlights(parent),
            k::ASYNC_KEYWORD => self.async_highlights(node),
            k::YIELD_KEYWORD => self.yield_highlights(node),
            k::IN_KEYWORD | k::OUT_KEYWORD => Vec::new(),
            _ => {
                // The `export` of `export as namespace` is a modifier's keyword to this test,
                // though no node of its own.
                if (location.keyword.is_none() || parent_kind == k::NAMESPACE_EXPORT_DECLARATION)
                    && is_modifier_kind(keyword)
                    && (u::is_declaration(self.tree(parent), parent.id) || parent_kind == k::VARIABLE_STATEMENT)
                {
                    self.modifier_highlights(keyword, parent)
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn declaration_keyword_highlights(&mut self, declaration: Node, kinds: &[u16], words: &[&str]) -> Vec<Highlight> {
        let symbol = self.node_symbol(declaration);
        if symbol == 0 {
            return Vec::new();
        }
        let mut highlights = Vec::new();
        for other in self.symbol(symbol).declarations.clone() {
            if other.file != declaration.file || !kinds.contains(&self.kind(other)) {
                continue;
            }
            let from = self.after_modifiers(other);
            highlights.extend(words.iter().find_map(|word| self.keyword_at(other, from, word)));
        }
        highlights
    }

    fn owned_throws(&self, node: Node, found: &mut Vec<Node>) {
        match self.kind(node) {
            k::THROW_STATEMENT => found.push(node),
            k::TRY_STATEMENT => {
                let clause = self.child(node, F::CatchClause);
                let block = if clause.is_some() { clause } else { self.child(node, F::TryBlock) };
                if block.is_some() {
                    self.owned_throws(block, found);
                }
                let finally = self.child(node, F::FinallyBlock);
                if finally.is_some() {
                    self.owned_throws(finally, found);
                }
            }
            _ if u::is_function_like(self.tree(node), node.id) => {}
            _ => {
                for child in self.children_of(node) {
                    self.owned_throws(child, found);
                }
            }
        }
    }

    fn returns_of(&self, node: Node, found: &mut Vec<Node>) {
        match self.kind(node) {
            k::RETURN_STATEMENT => found.push(node),
            _ if u::is_function_like(self.tree(node), node.id) => {}
            _ => {
                for child in self.children_of(node) {
                    self.returns_of(child, found);
                }
            }
        }
    }

    fn is_function_block(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(node) == k::BLOCK && parent.is_some() && u::is_function_like(self.tree(parent), parent.id)
    }

    fn throw_owner(&self, statement: Node) -> Option<Node> {
        let mut child = statement;
        loop {
            let parent = self.parent(child);
            if parent.is_none() {
                return None;
            }
            if self.is_function_block(parent) || self.kind(parent) == k::SOURCE_FILE {
                return Some(parent);
            }
            if self.kind(parent) == k::TRY_STATEMENT
                && self.child(parent, F::TryBlock) == child
                && self.child(parent, F::CatchClause).is_some()
            {
                return Some(child);
            }
            child = parent;
        }
    }

    fn throw_highlights(&mut self, statement: Node) -> Vec<Highlight> {
        let Some(owner) = self.throw_owner(statement) else { return Vec::new() };
        let mut throws = Vec::new();
        self.owned_throws(owner, &mut throws);
        let mut highlights: Vec<Highlight> = throws.into_iter().filter_map(|t| self.first_keyword(t, &["throw"])).collect();
        if self.is_function_block(owner) {
            let mut returns = Vec::new();
            self.returns_of(owner, &mut returns);
            highlights.extend(returns.into_iter().filter_map(|r| self.first_keyword(r, &["return"])));
        }
        highlights
    }

    fn containing_function_of(&self, node: Node) -> Option<Node> {
        let found = u::containing_function(self.tree(node), node.id);
        (found != 0).then(|| self.at(node, found))
    }

    fn return_highlights(&mut self, statement: Node) -> Vec<Highlight> {
        let Some(function) = self.containing_function_of(statement) else { return Vec::new() };
        let body = self.body(function);
        if body.is_none() || self.kind(body) != k::BLOCK {
            return Vec::new();
        }
        let mut returns = Vec::new();
        self.returns_of(body, &mut returns);
        let mut highlights: Vec<Highlight> = returns.into_iter().filter_map(|r| self.first_keyword(r, &["return"])).collect();
        let mut throws = Vec::new();
        self.owned_throws(body, &mut throws);
        highlights.extend(throws.into_iter().filter_map(|t| self.first_keyword(t, &["throw"])));
        highlights
    }

    fn try_highlights(&mut self, statement: Node) -> Vec<Highlight> {
        let mut highlights: Vec<Highlight> = self.first_keyword(statement, &["try"]).into_iter().collect();
        let clause = self.child(statement, F::CatchClause);
        if clause.is_some() {
            highlights.extend(self.first_keyword(clause, &["catch"]));
        }
        let finally = self.child(statement, F::FinallyBlock);
        if finally.is_some() {
            let before = if clause.is_some() { clause } else { self.child(statement, F::TryBlock) };
            highlights.extend(self.keyword_at(statement, self.end(before), "finally"));
        }
        highlights
    }

    fn jumps_of(&self, node: Node, found: &mut Vec<Node>) {
        match self.kind(node) {
            k::BREAK_STATEMENT | k::CONTINUE_STATEMENT => found.push(node),
            _ if u::is_function_like(self.tree(node), node.id) => {}
            _ => {
                for child in self.children_of(node) {
                    self.jumps_of(child, found);
                }
            }
        }
    }

    fn is_labeled_by(&self, node: Node, label: ferroedit_ts_syntax::ast::Atom) -> bool {
        let mut owner = self.parent(node);
        while owner.is_some() && self.kind(owner) == k::LABELED_STATEMENT {
            if self.text(self.child(owner, F::Label)) == label {
                return true;
            }
            owner = self.parent(owner);
        }
        false
    }

    fn break_owner(&self, statement: Node) -> Option<Node> {
        let label = self.child(statement, F::Label);
        let mut node = statement;
        while node.is_some() {
            match self.kind(node) {
                k::SWITCH_STATEMENT if self.kind(statement) == k::CONTINUE_STATEMENT => {}
                k::SWITCH_STATEMENT | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::WHILE_STATEMENT | k::DO_STATEMENT => {
                    if label.is_none() || self.is_labeled_by(node, self.text(label)) {
                        return Some(node);
                    }
                }
                _ if u::is_function_like(self.tree(node), node.id) => return None,
                _ => {}
            }
            node = self.parent(node);
        }
        None
    }

    fn loop_highlights(&mut self, statement: Node) -> Vec<Highlight> {
        let mut highlights = Vec::new();
        let kind = self.kind(statement);
        if let Some(first) = self.first_keyword(statement, &["for", "while", "do"]) {
            highlights.push(first);
            if kind == k::DO_STATEMENT {
                let body = self.child(statement, F::Statement);
                highlights.extend(self.keyword_at(statement, self.end(body), "while"));
            }
        }
        let body = self.child(statement, F::Statement);
        let mut jumps = Vec::new();
        if body.is_some() {
            self.jumps_of(body, &mut jumps);
        }
        for jump in jumps {
            if self.break_owner(jump) == Some(statement) {
                highlights.extend(self.first_keyword(jump, &["break", "continue"]));
            }
        }
        highlights
    }

    fn switch_highlights(&mut self, statement: Node) -> Vec<Highlight> {
        let mut highlights: Vec<Highlight> = self.first_keyword(statement, &["switch"]).into_iter().collect();
        let block = self.child(statement, F::CaseBlock);
        for clause in self.elements(block, F::Clauses) {
            highlights.extend(self.first_keyword(clause, &["case", "default"]));
            let mut jumps = Vec::new();
            self.jumps_of(clause, &mut jumps);
            for jump in jumps {
                if self.break_owner(jump) == Some(statement) {
                    highlights.extend(self.first_keyword(jump, &["break"]));
                }
            }
        }
        highlights
    }

    /// `modifierToFlag`, for the modifiers a declaration can carry.
    fn modifier_highlights(&mut self, modifier: u16, declaration: Node) -> Vec<Highlight> {
        let flag = match modifier {
            k::STATIC_KEYWORD => mf::STATIC,
            k::PUBLIC_KEYWORD => mf::PUBLIC,
            k::PROTECTED_KEYWORD => mf::PROTECTED,
            k::PRIVATE_KEYWORD => mf::PRIVATE,
            k::ABSTRACT_KEYWORD => mf::ABSTRACT,
            k::EXPORT_KEYWORD => mf::EXPORT,
            k::READONLY_KEYWORD => mf::READONLY,
            _ => 0,
        };
        let container = self.parent(declaration);
        if container.is_none() {
            return Vec::new();
        }
        let nodes = match self.kind(container) {
            k::MODULE_BLOCK | k::SOURCE_FILE | k::BLOCK | k::CASE_CLAUSE | k::DEFAULT_CLAUSE => {
                if flag & mf::ABSTRACT != 0 && self.kind(declaration) == k::CLASS_DECLARATION {
                    let mut nodes = self.elements(declaration, F::Members);
                    nodes.push(declaration);
                    nodes
                } else {
                    self.elements(container, F::Statements)
                }
            }
            k::CONSTRUCTOR | k::METHOD_DECLARATION | k::FUNCTION_DECLARATION => {
                let mut nodes = self.elements(container, F::Parameters);
                let class = self.parent(container);
                if u::is_class_like(self.tree(class), class.id) {
                    nodes.extend(self.elements(class, F::Members));
                }
                nodes
            }
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION | k::TYPE_LITERAL => {
                let mut nodes = self.elements(container, F::Members);
                if flag & (mf::PUBLIC | mf::PRIVATE | mf::PROTECTED | mf::READONLY) != 0 {
                    let constructor = nodes.iter().copied().find(|&m| self.kind(m) == k::CONSTRUCTOR);
                    if let Some(constructor) = constructor {
                        nodes.extend(self.elements(constructor, F::Parameters));
                    }
                } else if flag & mf::ABSTRACT != 0 {
                    nodes.push(container);
                }
                nodes
            }
            _ => return Vec::new(),
        };
        let mut highlights = Vec::new();
        for node in nodes {
            let found = self.elements(node, F::Modifiers).into_iter().find(|&m| self.kind(m) == modifier);
            if let Some(found) = found {
                highlights.push(self.highlight_of_node(found));
            }
        }
        highlights
    }

    /// The nodes under one that a function's `await` or `yield` can be in.
    fn walk_without_crossing_functions(&self, node: Node, wanted: u16, found: &mut Vec<Node>) {
        if self.kind(node) == wanted {
            found.push(node);
        }
        let stops = u::is_function_like(self.tree(node), node.id)
            || u::is_class_like(self.tree(node), node.id)
            || matches!(self.kind(node), k::INTERFACE_DECLARATION | k::MODULE_DECLARATION | k::TYPE_ALIAS_DECLARATION)
            || is_type_node_kind(self.kind(node));
        if !stops {
            for child in self.children_of(node) {
                self.walk_without_crossing_functions(child, wanted, found);
            }
        }
    }

    fn async_highlights(&mut self, node: Node) -> Vec<Highlight> {
        let Some(function) = self.containing_function_of(node) else { return Vec::new() };
        let mut highlights = Vec::new();
        for modifier in self.elements(function, F::Modifiers) {
            if self.kind(modifier) == k::ASYNC_KEYWORD {
                highlights.push(self.highlight_of_node(modifier));
            }
        }
        let mut awaits = Vec::new();
        for child in self.children_of(function) {
            self.walk_without_crossing_functions(child, k::AWAIT_EXPRESSION, &mut awaits);
        }
        highlights.extend(awaits.into_iter().filter_map(|a| self.first_keyword(a, &["await"])));
        highlights
    }

    fn yield_highlights(&mut self, node: Node) -> Vec<Highlight> {
        let Some(function) = self.containing_function_of(node) else { return Vec::new() };
        let mut yields = Vec::new();
        for child in self.children_of(function) {
            self.walk_without_crossing_functions(child, k::YIELD_EXPRESSION, &mut yields);
        }
        yields.into_iter().filter_map(|y| self.first_keyword(y, &["yield"])).collect()
    }

    fn if_else_highlights(&mut self, mut statement: Node) -> Vec<Highlight> {
        loop {
            let parent = self.parent(statement);
            if self.kind(parent) != k::IF_STATEMENT || self.child(parent, F::ElseStatement) != statement {
                break;
            }
            statement = parent;
        }
        let mut keywords: Vec<(bool, Highlight)> = Vec::new();
        loop {
            if let Some(found) = self.first_keyword(statement, &["if"]) {
                keywords.push((false, found));
            }
            let other = self.child(statement, F::ElseStatement);
            if other.is_some() {
                let then = self.child(statement, F::ThenStatement);
                if let Some(found) = self.keyword_at(statement, self.end(then), "else") {
                    keywords.push((true, found));
                }
            }
            if other.is_none() || self.kind(other) != k::IF_STATEMENT {
                break;
            }
            statement = other;
        }
        let source = self.source(statement);
        let mut highlights = Vec::new();
        let mut i = 0;
        while i < keywords.len() {
            let (is_else, highlight) = keywords[i].clone();
            if is_else && i + 1 < keywords.len() {
                // `else if` on one line is one highlight.
                let next = keywords[i + 1].1.clone();
                let between = (highlight.start + highlight.length) as usize..next.start as usize;
                if source[between].iter().all(|&c| matches!(c, 9 | 11 | 12 | 32 | 0xa0 | 0xfeff)) {
                    let length = next.start + next.length - highlight.start;
                    highlights.push(Highlight { start: highlight.start, length, kind: "reference" });
                    i += 2;
                    continue;
                }
            }
            highlights.push(highlight);
            i += 1;
        }
        highlights
    }
}

fn is_iteration(kind: u16) -> bool {
    matches!(kind, k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::WHILE_STATEMENT | k::DO_STATEMENT)
}
