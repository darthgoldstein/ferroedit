//! `ChangeTracker.addJSDocTags` and `filterJSDocTags`: the comment above a declaration is taken
//! out and written again from its parts, as the printer writes them.

use ferroedit_ts_syntax::ast::bits;
use ferroedit_ts_syntax::chars::skip_trivia_ex;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::Node;
use super::member_fixes::indentation_text;
use super::Checker;

/// A tag as the printer writes it.
pub(crate) struct DocTag {
    pub(crate) kind: u16,
    /// The name of a `@param` tag, which is what two of them are merged by.
    name: Vec<u16>,
    /// Everything but the comment.
    head: Vec<u16>,
    /// `head` with the name out of brackets.
    plain_head: Vec<u16>,
    comment: Vec<u16>,
    /// What an `@overload` writes on the lines after it.
    lines: Vec<Vec<u16>>,
}

impl DocTag {
    fn text(&self) -> Vec<u16> {
        let mut text = self.head.clone();
        if !self.comment.is_empty() {
            text.push(32);
            text.extend_from_slice(&self.comment);
        }
        text
    }

    /// `createJSDocParameterTag`
    pub(crate) fn parameter(name: &[u16], type_text: &[u16], bracketed: bool) -> DocTag {
        let plain = [units("@param {"), type_text.to_vec(), units("} "), name.to_vec()].concat();
        let head = if bracketed { [units("@param {"), type_text.to_vec(), units("} ["), name.to_vec(), units("]")].concat() } else { plain.clone() };
        DocTag { kind: k::JS_DOC_PARAMETER_TAG, name: name.to_vec(), head, plain_head: plain, comment: Vec::new(), lines: Vec::new() }
    }

    /// A tag of one type: `@type`, `@returns` or `@this`.
    pub(crate) fn typed(kind: u16, type_text: &[u16]) -> DocTag {
        let tag = match kind {
            k::JS_DOC_RETURN_TAG => "@returns {",
            k::JS_DOC_THIS_TAG => "@this {",
            _ => "@type {",
        };
        let head = [units(tag), type_text.to_vec(), units("}")].concat();
        DocTag { kind, name: Vec::new(), plain_head: head.clone(), head, comment: Vec::new(), lines: Vec::new() }
    }

    pub(crate) fn simple(kind: u16, tag: &str) -> DocTag {
        let head = units(tag);
        DocTag { kind, name: Vec::new(), plain_head: head.clone(), head, comment: Vec::new(), lines: Vec::new() }
    }
}

impl<'p> Checker<'p> {
    /// A type written in a comment, as the printer writes it again.
    fn emit_doc_type(&mut self, node: Node) -> Vec<u16> {
        let list = |c: &mut Self, nodes: Vec<Node>, separator: &str| -> Vec<u16> {
            let printed: Vec<Vec<u16>> = nodes.into_iter().map(|n| c.emit_doc_type(n)).collect();
            printed.join(&units(separator)[..])
        };
        match self.kind(node) {
            k::TYPE_REFERENCE => {
                let name = self.child(node, F::TypeName);
                let mut text = self.text_of_node(name);
                let arguments = self.elements(node, F::TypeArguments);
                if !arguments.is_empty() {
                    text.push(u16::from(b'<'));
                    text.extend(list(self, arguments, ", "));
                    text.push(u16::from(b'>'));
                }
                text
            }
            k::UNION_TYPE | k::INTERSECTION_TYPE => {
                let separator = if self.kind(node) == k::UNION_TYPE { " | " } else { " & " };
                let types = self.elements(node, F::Types);
                list(self, types, separator)
            }
            k::ARRAY_TYPE => {
                let element = self.child(node, F::ElementType);
                [self.emit_doc_type(element), units("[]")].concat()
            }
            k::PARENTHESIZED_TYPE => {
                let inner = self.type_node(node);
                [units("("), self.emit_doc_type(inner), units(")")].concat()
            }
            k::TUPLE_TYPE => {
                let elements = self.elements(node, F::Elements);
                [units("["), list(self, elements, ", "), units("]")].concat()
            }
            k::JS_DOC_NULLABLE_TYPE => {
                let inner = self.type_node(node);
                [units("?"), self.emit_doc_type(inner)].concat()
            }
            k::JS_DOC_NON_NULLABLE_TYPE => {
                let inner = self.type_node(node);
                [units("!"), self.emit_doc_type(inner)].concat()
            }
            k::JS_DOC_OPTIONAL_TYPE => {
                let inner = self.type_node(node);
                [self.emit_doc_type(inner), units("=")].concat()
            }
            k::JS_DOC_VARIADIC_TYPE => {
                let inner = self.type_node(node);
                [units("..."), self.emit_doc_type(inner)].concat()
            }
            _ => self.text_of_node(node),
        }
    }

    /// The text of a `comment`: a string, or text and links.
    fn doc_comment_pieces(&mut self, node: Node) -> Vec<Vec<u16>> {
        if self.has_list(node, F::Comment) {
            return self
                .elements(node, F::Comment)
                .into_iter()
                .map(|piece| {
                    if self.kind(piece) == k::JS_DOC_TEXT {
                        self.atoms.get(self.text(piece)).to_vec()
                    } else {
                        self.text_of_node(piece)
                    }
                })
                .collect();
        }
        let text = self.atoms.get(self.text(node)).to_vec();
        if text.is_empty() { Vec::new() } else { vec![text] }
    }

    fn emit_doc_tag(&mut self, tag: Node, rename: Option<&[u16]>) -> DocTag {
        let kind = self.kind(tag);
        let comment = self.doc_comment_pieces(tag).concat();
        let tag_name = self.child(tag, F::TagName);
        let mut head = [units("@"), self.text_of_node(tag_name)].concat();
        let mut name = Vec::new();
        let type_of = |c: &mut Self| -> Vec<u16> {
            let written = c.tag_type_node(tag);
            if written.is_none() {
                return Vec::new();
            }
            [units(" {"), c.emit_doc_type(written), units("}")].concat()
        };
        let plain_head;
        let mut lines = Vec::new();
        match kind {
            k::JS_DOC_OVERLOAD_TAG => {
                // Neither the tag's name nor anything else of its line but the comment is written.
                let signature = self.child(tag, F::TypeExpression);
                if signature.is_some() {
                    for parameter in self.elements(signature, F::Parameters) {
                        lines.push(self.emit_doc_tag(parameter, None).text());
                    }
                    let returns = self.child(signature, F::Type);
                    if returns.is_some() {
                        lines.push(self.emit_doc_tag(returns, None).text());
                    }
                }
                return DocTag { kind, name, head: comment.clone(), plain_head: comment, comment: Vec::new(), lines };
            }
            k::JS_DOC_PARAMETER_TAG | k::JS_DOC_PROPERTY_TAG => {
                head.extend(type_of(self));
                let written = self.name(tag);
                name = rename.map_or_else(|| self.text_of_node(written), <[u16]>::to_vec);
                let bracketed = self.tree(tag).node(tag.id).bits & bits::BRACKETED != 0;
                let plain = [head.clone(), units(" "), name.clone()].concat();
                head = if bracketed { [head, units(" ["), name.clone(), units("]")].concat() } else { plain.clone() };
                plain_head = plain;
            }
            k::JS_DOC_RETURN_TAG
            | k::JS_DOC_TYPE_TAG
            | k::JS_DOC_THIS_TAG
            | k::JS_DOC_ENUM_TAG
            | k::JS_DOC_THROWS_TAG
            | k::JS_DOC_SATISFIES_TAG => {
                head.extend(type_of(self));
                plain_head = head.clone();
            }
            k::JS_DOC_TAG | k::JS_DOC_CLASS_TAG | k::JS_DOC_OVERRIDE_TAG => plain_head = head.clone(),
            // The printer has nothing to say for these: their line is left empty.
            k::JS_DOC_AUTHOR_TAG
            | k::JS_DOC_DEPRECATED_TAG
            | k::JS_DOC_PUBLIC_TAG
            | k::JS_DOC_PRIVATE_TAG
            | k::JS_DOC_PROTECTED_TAG
            | k::JS_DOC_READONLY_TAG => {
                return DocTag { kind, name, head: Vec::new(), plain_head: Vec::new(), comment: Vec::new(), lines: Vec::new() };
            }
            _ => {
                // Kept as written, without the margin of the lines after it.
                let mut text = self.text_of_node(tag);
                while matches!(text.last(), Some(&(9 | 10 | 13 | 32 | 42))) {
                    text.pop();
                }
                return DocTag { kind, name, head: text.clone(), plain_head: text, comment: Vec::new(), lines: Vec::new() };
            }
        }
        DocTag { kind, name, head, plain_head, comment, lines }
    }

    fn doc_tags_written(&mut self, host: Node) -> Vec<DocTag> {
        let mut tags = Vec::new();
        for doc in self.js_docs(host) {
            for tag in self.elements(doc, F::Tags) {
                tags.push(self.emit_doc_tag(tag, None));
            }
        }
        tags
    }

    /// `addJSDocTags`: a new tag takes the place of one that says the same thing.
    pub(crate) fn add_doc_tags(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, host: Node, new: Vec<DocTag>) {
        let mut tags = self.doc_tags_written(host);
        let mut added = Vec::new();
        for tag in new {
            let merged = tags.iter_mut().find(|old| {
                old.kind == tag.kind
                    && match tag.kind {
                        k::JS_DOC_PARAMETER_TAG => old.name == tag.name,
                        k::JS_DOC_RETURN_TAG | k::JS_DOC_TYPE_TAG => true,
                        _ => false,
                    }
            });
            match merged {
                Some(old) => {
                    old.head = tag.plain_head;
                    old.plain_head = old.head.clone();
                }
                None => added.push(tag),
            }
        }
        tags.extend(added);
        self.replace_doc_comment(fixes, tracker, host, tags);
    }

    /// `filterJSDocTags`
    pub(crate) fn keep_doc_tags(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, host: Node, keep: impl Fn(u32) -> bool) {
        let mut tags = Vec::new();
        for doc in self.js_docs(host) {
            for tag in self.elements(doc, F::Tags) {
                if keep(tag.id) {
                    tags.push(self.emit_doc_tag(tag, None));
                }
            }
        }
        self.replace_doc_comment(fixes, tracker, host, tags);
    }

    /// `getCodeActionsToFixUnmatchedParameter`
    pub(crate) fn fix_unmatched_parameter(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let file = fixes.file;
        let count = self.program.files[file as usize].tree.nodes.len() as u32;
        let found = (1..count).map(|id| Node { file, id }).find(|&n| {
            self.kind(n) == k::JS_DOC_PARAMETER_TAG && {
                let name = self.name(n);
                name.is_some() && self.kind(name) == k::IDENTIFIER && self.fix_start(name) == start
            }
        });
        let Some(tag) = found else { return };
        let tree = self.tree(tag);
        let host = u::js_doc_host(tree, tag.id);
        let signature = u::host_signature_from_js_doc(tree, tag.id);
        if host == 0 || signature == 0 {
            return;
        }
        let (host, signature) = (self.at(tag, host), self.at(tag, signature));
        let written = self.name(tag);
        let name = self.text_of_node(written);

        let mut tracker = Tracker::default();
        self.keep_doc_tags(fixes, &mut tracker, host, |id| id != tag.id);
        self.fix(fixes, tracker, "deleteUnmatchedParameter", description(d::Delete_unused_param_tag_0, &[&name]), out);

        let parameters = self.elements(signature, F::Parameters);
        if parameters.is_empty() {
            return;
        }
        let tags: Vec<Node> = u::js_doc_tags(self.tree(signature), signature.id).into_iter().map(|t| self.at(signature, t)).collect();
        let named: Vec<Vec<u16>> = tags
            .iter()
            .copied()
            .filter(|&t| self.kind(t) == k::JS_DOC_PARAMETER_TAG && self.kind(self.name(t)) == k::IDENTIFIER)
            .map(|t| self.text_u16(self.name(t)).to_vec())
            .collect();
        let free = parameters.into_iter().map(|p| self.name(p)).find_map(|n| {
            (self.kind(n) == k::IDENTIFIER && !named.contains(&self.text_u16(n).to_vec())).then(|| self.text_of_node(n))
        });
        let Some(free) = free else { return };
        let renamed: Vec<DocTag> = tags.into_iter().map(|t| self.emit_doc_tag(t, (t == tag).then_some(free.as_slice()))).collect();
        let mut tracker = Tracker::default();
        self.replace_doc_comment(fixes, &mut tracker, host, renamed);
        self.fix(fixes, tracker, "renameUnmatchedParameter", description(d::Rename_param_tag_name_0_to_1, &[&name, &free]), out);
    }

    /// `replaceJSDocComment` and `insertJsdocCommentBefore`
    pub(crate) fn replace_doc_comment(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, host: Node, tags: Vec<DocTag>) {
        // The comment of a function assigned to a name stands before the whole statement.
        let target = if self.kind(host) == k::ARROW_FUNCTION {
            let parent = self.parent(host);
            if self.kind(parent) == k::PROPERTY_DECLARATION { parent } else { self.parent(self.parent(host)) }
        } else {
            host
        };
        let docs = self.js_docs(host);
        let mut pieces = Vec::new();
        for &doc in &docs {
            pieces.extend(self.doc_comment_pieces(doc));
        }
        // A comment of one line with no words of its own stays on one line.
        let one_line = docs.len() == 1
            && pieces.is_empty()
            && !fixes.text[self.fix_start(docs[0]) as usize..self.end(docs[0]) as usize].contains(&10);
        for &doc in &docs {
            let start = self.fix_start(doc) as usize;
            let mut from = start;
            while from > 0 && !matches!(fixes.text[from - 1], 10 | 13 | 0x2028 | 0x2029) {
                from -= 1;
            }
            let end = self.end(doc) as usize;
            let after = skip_trivia_ex(fixes.text, end, true, false, false);
            let end = if after != end && matches!(fixes.text.get(after - 1), Some(&(10 | 13 | 0x2028 | 0x2029))) { after } else { end };
            tracker.changes.push((fixes.file, from as u32, end as u32, Vec::new()));
        }
        let start = self.fix_start(target) as usize;
        let mut from = start;
        while from > 0 && matches!(fixes.text[from - 1], 9 | 11 | 12 | 32) {
            from -= 1;
        }
        // The indentation of the position, as `getFormattedTextOfNode` asks for it: not that of
        // the line, which may be written otherwise.
        let columns = {
            let mut cst = ferroedit_ts_services::cst::Cst::new(&mut fixes.tree, fixes.text);
            let line_start = from == 0 || matches!(fixes.text[from - 1], 10 | 13 | 0x2028 | 0x2029);
            ferroedit_ts_services::formatting::indentation_at(&mut cst, start, line_start && from == start, &fixes.options)
        };
        let inner = indentation_text(columns, &fixes.options);
        let indentation = fixes.text[from..start].to_vec();
        let mut comment = units("/**");
        let text = pieces.join(&units("\n")[..]);
        if !text.is_empty() {
            for line in text.split(|&c| c == 10) {
                comment.push(10);
                comment.extend_from_slice(&inner);
                comment.extend(units(" * "));
                comment.extend_from_slice(line.strip_suffix(&[13]).unwrap_or(line));
            }
        }
        if one_line && tags.len() == 1 && tags[0].kind == k::JS_DOC_TYPE_TAG {
            comment.push(32);
            comment.extend(tags[0].text());
        } else {
            for tag in &tags {
                comment.push(10);
                comment.extend_from_slice(&inner);
                comment.extend(units(" * "));
                // A type printed over several lines goes on at the comment's indentation.
                for (i, line) in tag.text().split(|&c| c == 10).enumerate() {
                    if i > 0 {
                        comment.push(10);
                        comment.extend_from_slice(&inner);
                    }
                    comment.extend_from_slice(line);
                }
                for line in &tag.lines {
                    comment.push(10);
                    comment.extend_from_slice(&inner);
                    comment.extend(units(" * "));
                    comment.extend_from_slice(line);
                }
            }
            if !tags.is_empty() {
                comment.push(10);
                comment.extend_from_slice(&inner);
            }
        }
        comment.extend(units(" */"));
        comment.push(10);
        comment.extend(indentation);
        tracker.changes.push((fixes.file, start as u32, start as u32, comment));
    }
}
