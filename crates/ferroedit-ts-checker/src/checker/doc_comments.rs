//! What hover shows of doc comments: `getJsDocCommentsFromDeclarations`,
//! `getJsDocTagsFromDeclarations` and their inheritance from base types.

use ferroedit_ts_syntax::hash::HashSet;

use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::quick_info::Tag;
use super::Checker;

/// The text of a comment, in the pieces TypeScript gives an editor.
type Parts = Vec<Vec<u16>>;

fn flatten(parts: Vec<Parts>) -> Vec<u16> {
    let mut text = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            text.push(u16::from(b'\n'));
        }
        for piece in part {
            text.extend(piece);
        }
    }
    text
}

fn name_end(text: &[u16]) -> usize {
    let scheme = utf16("://");
    if text.starts_with(&scheme) {
        return text.iter().position(|&c| c == u16::from(b'|')).unwrap_or(text.len());
    }
    if text.starts_with(&utf16("()")) {
        return 2;
    }
    if text.first() == Some(&u16::from(b'<')) {
        let mut depth = 0;
        for (i, &c) in text.iter().enumerate() {
            if c == u16::from(b'<') {
                depth += 1;
            }
            if c == u16::from(b'>') {
                depth -= 1;
            }
            if depth == 0 {
                return i + 1;
            }
        }
    }
    0
}

impl<'p> Checker<'p> {
    /// The `comment` of a comment or tag: nothing, a string or text and links.
    fn comment_parts(&mut self, node: Node) -> Option<Parts> {
        if self.has_list(node, F::Comment) {
            let mut parts = Vec::new();
            for piece in self.elements(node, F::Comment) {
                if self.kind(piece) == k::JS_DOC_TEXT {
                    parts.push(self.atoms.get(self.text(piece)).to_vec());
                } else {
                    parts.extend(self.link_parts(piece));
                }
            }
            return Some(parts);
        }
        let text = self.atoms.get(self.text(node)).to_vec();
        (!text.is_empty()).then(|| vec![text])
    }

    /// `getTextOfJSDocComment`
    pub(crate) fn js_doc_comment_text(&mut self, node: Node) -> Option<Vec<u16>> {
        self.comment_parts(node).map(|parts| parts.concat())
    }

    fn link_parts(&mut self, link: Node) -> Parts {
        let prefix = match self.kind(link) {
            k::JS_DOC_LINK => "{@link ",
            k::JS_DOC_LINK_CODE => "{@linkcode ",
            _ => "{@linkplain ",
        };
        let mut parts = vec![utf16(prefix)];
        let written = self.atoms.get(self.text(link)).to_vec();
        let name = self.name(link);
        if name.is_none() {
            if !written.is_empty() {
                parts.push(written);
            }
        } else {
            let symbol = self.get_symbol_at_location(name);
            let suffix = name_end(&written).min(written.len());
            let mut shown = self.text_of_node(name);
            shown.extend_from_slice(&written[..suffix]);
            let mut rest = written[suffix..].to_vec();
            if rest.first() == Some(&u16::from(b'|')) {
                let mut start = 1;
                while rest.get(start) == Some(&32) {
                    start += 1;
                }
                rest.drain(..start);
            }
            let target = if symbol != 0 && self.symbol(symbol).flags & crate::generated::flags::symbol_flags::ALIAS != 0 {
                self.resolve_alias(symbol)
            } else {
                symbol
            };
            if target != 0 && !self.symbol(target).declarations.is_empty() {
                parts.push(shown);
                if !rest.is_empty() {
                    parts.push(rest);
                }
            } else {
                let separate = suffix == 0 || (written.get(suffix) == Some(&u16::from(b'|')) && shown.last() != Some(&32));
                if separate {
                    shown.push(32);
                }
                shown.extend(rest);
                parts.push(shown);
            }
        }
        parts.push(utf16("}"));
        parts
    }

    fn comment_having_nodes(&self, declaration: Node) -> Vec<Node> {
        match self.kind(declaration) {
            k::JS_DOC_PARAMETER_TAG | k::JS_DOC_PROPERTY_TAG => vec![declaration],
            k::JS_DOC_CALLBACK_TAG | k::JS_DOC_TYPEDEF_TAG => vec![declaration, self.parent(declaration)],
            k::JS_DOC_SIGNATURE if self.kind(self.parent(declaration)) == k::JS_DOC_OVERLOAD_TAG => {
                vec![self.parent(self.parent(declaration))]
            }
            _ => u::js_doc_comments_and_tags(self.tree(declaration), declaration.id)
                .into_iter()
                .map(|id| Node { file: declaration.file, id })
                .collect(),
        }
    }

    fn comments_of_declarations(&mut self, declarations: &[Node]) -> Vec<u16> {
        let mut all: Vec<Parts> = Vec::new();
        let mut seen = HashSet::default();
        for &declaration in declarations {
            if !seen.insert(declaration) {
                continue;
            }
            for doc in self.comment_having_nodes(declaration) {
                let tags = if self.kind(doc) == k::JS_DOC { self.elements(doc, F::Tags) } else { Vec::new() };
                let inherit = tags.iter().copied().find(|&t| {
                    self.kind(t) == k::JS_DOC_TAG && {
                        let name = self.child(t, F::TagName);
                        let name = self.atoms.get(self.text(name));
                        name == utf16("inheritDoc").as_slice() || name == utf16("inheritdoc").as_slice()
                    }
                });
                let comment = self.comment_parts(doc);
                if comment.is_none() && inherit.is_none() {
                    continue;
                }
                // A comment that declares a type describes the type, not the node under it.
                if self.kind(doc) == k::JS_DOC
                    && !matches!(self.kind(declaration), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG)
                    && tags.iter().any(|&t| matches!(self.kind(t), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG))
                    && !tags.iter().any(|&t| matches!(self.kind(t), k::JS_DOC_PARAMETER_TAG | k::JS_DOC_RETURN_TAG))
                {
                    continue;
                }
                let mut parts = comment.unwrap_or_default();
                if let Some(inherit) = inherit {
                    parts.extend(self.comment_parts(inherit).unwrap_or_default());
                }
                if !all.contains(&parts) {
                    all.push(parts);
                }
            }
        }
        flatten(all)
    }

    fn tag_of(&mut self, tag: Node) -> Tag {
        let kind = self.kind(tag);
        let name_node = self.child(tag, F::TagName);
        let name = self.atoms.get(self.text(name_node)).to_vec();
        let comment = self.comment_parts(tag);
        let written = match kind {
            k::JS_DOC_THROWS_TAG => self.child(tag, F::TypeExpression),
            k::JS_DOC_IMPLEMENTS_TAG | k::JS_DOC_AUGMENTS_TAG => self.child(tag, F::Class),
            k::JS_DOC_TYPE_TAG | k::JS_DOC_SATISFIES_TAG => self.child(tag, F::TypeExpression),
            k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG => {
                let full = self.child(tag, F::Name);
                if full.is_some() {
                    full
                } else {
                    self.child(tag, F::FullName)
                }
            }
            k::JS_DOC_PROPERTY_TAG | k::JS_DOC_PARAMETER_TAG | k::JS_DOC_SEE_TAG => self.child(tag, F::Name),
            _ => Node::NONE,
        };
        let text = if kind == k::JS_DOC_TEMPLATE_TAG {
            let mut parts = Vec::new();
            let constraint = self.child(tag, F::Constraint);
            if constraint.is_some() {
                parts.push(self.text_of_node(constraint));
            }
            let parameters = self.elements(tag, F::TypeParameters);
            if !parameters.is_empty() && !parts.is_empty() {
                parts.push(utf16(" "));
            }
            for (i, &parameter) in parameters.iter().enumerate() {
                parts.push(self.text_of_node(parameter));
                if i + 1 != parameters.len() {
                    parts.push(utf16(","));
                    parts.push(utf16(" "));
                }
            }
            if let Some(comment) = comment {
                parts.push(utf16(" "));
                parts.extend(comment);
            }
            Some(parts)
        } else if written.is_some() {
            let written = self.text_of_node(written);
            Some(match comment {
                Some(comment) => {
                    let link = written == utf16("http") || written == utf16("https");
                    let mut parts = vec![written];
                    if !link {
                        parts.push(utf16(" "));
                    }
                    parts.extend(comment);
                    parts
                }
                None => vec![written],
            })
        } else {
            comment
        };
        Tag { name, text }
    }

    fn property_tags(&mut self, tag: Node, out: &mut Vec<Tag>) {
        if !matches!(self.kind(tag), k::JS_DOC_PARAMETER_TAG | k::JS_DOC_PROPERTY_TAG)
            || self.tree(tag).node(tag.id).bits & ferroedit_ts_syntax::ast::bits::NAME_FIRST == 0
        {
            return;
        }
        let expression = self.child(tag, F::TypeExpression);
        let literal = if expression.is_some() { self.type_node(expression) } else { Node::NONE };
        if literal.is_none() || self.kind(literal) != k::JS_DOC_TYPE_LITERAL {
            return;
        }
        for property in self.elements(literal, F::JsDocPropertyTags) {
            let info = self.tag_of(property);
            out.push(info);
            self.property_tags(property, out);
        }
    }

    fn tags_of_declarations(&mut self, declarations: &[Node]) -> Vec<Tag> {
        let mut out = Vec::new();
        let mut seen = HashSet::default();
        for &declaration in declarations {
            if !seen.insert(declaration) {
                continue;
            }
            let tags: Vec<Node> = u::js_doc_tags(self.tree(declaration), declaration.id)
                .into_iter()
                .map(|id| Node { file: declaration.file, id })
                .collect();
            if tags.iter().any(|&t| matches!(self.kind(t), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG))
                && !tags.iter().any(|&t| matches!(self.kind(t), k::JS_DOC_PARAMETER_TAG | k::JS_DOC_RETURN_TAG))
            {
                continue;
            }
            for tag in tags {
                let info = self.tag_of(tag);
                out.push(info);
                self.property_tags(tag, &mut out);
            }
        }
        out
    }

    fn has_inherit_doc_tag(&self, declaration: Node) -> bool {
        u::js_doc_tags(self.tree(declaration), declaration.id).into_iter().any(|id| {
            let tag = Node { file: declaration.file, id };
            let name = self.child(tag, F::TagName);
            let name = self.atoms.get(self.text(name));
            name == utf16("inheritDoc").as_slice() || name == utf16("inheritdoc").as_slice()
        })
    }

    /// The same member in the first base type that has one.
    fn base_members(&mut self, declaration: Node, seen: &mut HashSet<SymbolId>) -> Option<SymbolId> {
        let parent = self.parent(declaration);
        if parent.is_none() {
            return None;
        }
        let holder = if self.kind(parent) == k::CONSTRUCTOR { self.parent(parent) } else { parent };
        if !matches!(self.kind(holder), k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION) {
            return None;
        }
        let is_static = self.has_static_modifier(declaration);
        let name = self.get_symbol_of_declaration(declaration);
        if name == 0 {
            return None;
        }
        let name = self.symbol(name).name;
        for clause in self.elements(holder, F::HeritageClauses) {
            for super_type in self.elements(clause, F::Types) {
                let base = self.get_type_of_node(super_type);
                let base_symbol = self.ty(base).symbol;
                let t = if is_static && base_symbol != 0 { self.get_type_of_symbol(base_symbol) } else { base };
                let symbol = self.get_property_of_type(t, name);
                // A member already taken from leaves the next base to be asked (`firstDefined`).
                if symbol != 0 && seen.insert(symbol) {
                    return Some(symbol);
                }
            }
        }
        None
    }

    fn documentation_of(&mut self, declarations: &[Node], depth: u32) -> Vec<u16> {
        let mut doc = self.comments_of_declarations(declarations);
        if depth < 16 && (doc.is_empty() || declarations.iter().any(|&d| self.has_inherit_doc_tag(d))) {
            let mut seen = HashSet::default();
            for &declaration in declarations {
                let Some(symbol) = self.base_members(declaration, &mut seen) else { continue };
                let inherited_from = self.symbol(symbol).declarations.clone();
                let inherited = self.documentation_of(&inherited_from, depth + 1);
                // Inherited text comes first even when the base has none to give.
                if !doc.is_empty() {
                    let mut joined = inherited;
                    joined.push(u16::from(b'\n'));
                    joined.extend(doc);
                    doc = joined;
                } else {
                    doc = inherited;
                }
            }
        }
        doc
    }

    fn jsdoc_tags_of(&mut self, declarations: &[Node], depth: u32) -> Vec<Tag> {
        let mut tags = self.tags_of_declarations(declarations);
        if depth < 16 && (tags.is_empty() || declarations.iter().any(|&d| self.has_inherit_doc_tag(d))) {
            let mut seen = HashSet::default();
            for &declaration in declarations {
                let Some(symbol) = self.base_members(declaration, &mut seen) else { continue };
                let mut from = self.symbol(symbol).declarations.clone();
                let accessor = matches!(self.kind(declaration), k::GET_ACCESSOR | k::SET_ACCESSOR);
                if !accessor && from.len() != 1 {
                    continue;
                }
                if accessor {
                    let kind = self.kind(declaration);
                    let same: Vec<Node> = from.iter().copied().filter(|&d| self.kind(d) == kind).collect();
                    if !same.is_empty() {
                        from = same;
                    }
                }
                let mut inherited = self.jsdoc_tags_of(&from, depth + 1);
                inherited.extend(tags);
                tags = inherited;
            }
        }
        tags
    }

    pub(crate) fn symbol_documentation(&mut self, symbol: SymbolId) -> Vec<u16> {
        let mut declarations = self.symbol(symbol).declarations.clone();
        if declarations.is_empty() {
            let target = self.links(symbol).target;
            if target != 0 {
                let label = self.links(target).tuple_label_declaration;
                if label.is_some() {
                    declarations = vec![label];
                }
            }
        }
        self.documentation_of(&declarations, 0)
    }

    pub(crate) fn symbol_tags(&mut self, symbol: SymbolId) -> Vec<Tag> {
        let declarations = self.symbol(symbol).declarations.clone();
        self.jsdoc_tags_of(&declarations, 0)
    }

    /// The declarations of the accessor kind the context is in, if the symbol has any.
    fn accessor_declarations(&self, symbol: SymbolId, context: Node) -> Vec<Node> {
        if context.is_none() || !matches!(self.kind(context), k::GET_ACCESSOR | k::SET_ACCESSOR) {
            return Vec::new();
        }
        let kind = self.kind(context);
        self.symbol(symbol).declarations.iter().copied().filter(|&d| self.kind(d) == kind).collect()
    }

    pub(crate) fn contextual_documentation(&mut self, symbol: SymbolId, context: Node) -> Vec<u16> {
        let accessors = self.accessor_declarations(symbol, context);
        if !accessors.is_empty() {
            let doc = self.documentation_of(&accessors, 0);
            if !doc.is_empty() {
                return doc;
            }
        }
        self.symbol_documentation(symbol)
    }

    pub(crate) fn contextual_tags(&mut self, symbol: SymbolId, context: Node) -> Vec<Tag> {
        let accessors = self.accessor_declarations(symbol, context);
        if !accessors.is_empty() {
            let tags = self.jsdoc_tags_of(&accessors, 0);
            if !tags.is_empty() {
                return tags;
            }
        }
        self.symbol_tags(symbol)
    }

    fn signature_declarations(&self, signature: SignatureId) -> Vec<Node> {
        let declaration = self.signatures[signature as usize].declaration;
        if declaration.is_some() {
            vec![declaration]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn signature_documentation(&mut self, signature: SignatureId) -> Vec<u16> {
        let declarations = self.signature_declarations(signature);
        self.documentation_of(&declarations, 0)
    }

    pub(crate) fn signature_tags(&mut self, signature: SignatureId) -> Vec<Tag> {
        let declarations = self.signature_declarations(signature);
        self.jsdoc_tags_of(&declarations, 0)
    }
}
