//! `typeToString`: TypeScript builds a syntax node for the type and prints it. This builds the text,
//! keeping how tightly each piece binds so that the parentheses come out where the printer puts
//! them, and truncates as the node builder does.

use ferroedit_ts_emit::transform::Problem;
use ferroedit_ts_syntax::hash::{HashMap, HashSet};

use ferroedit_ts_syntax::chars::{is_identifier_start, is_identifier_text, leading_comment_ranges};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::scanner::{number_to_string, Scanner};
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

mod reuse;

use super::data::*;
use super::declaration_emit::Tracked;
use super::declared::utf16;
use super::properties::is_numeric_literal_name;
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, element_flags as ef, modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf,
    type_format_flags as tff,
};

/// The node builder's flags that matter here.
mod flags {
    pub const NO_TRUNCATION: u32 = 1;
    pub const WRITE_ARRAY_AS_GENERIC_TYPE: u32 = 2;
    pub const USE_FULLY_QUALIFIED_TYPE: u32 = 64;
}

pub(crate) const MAXIMUM_TRUNCATION_LENGTH: usize = 160;
const NO_TRUNCATION_MAXIMUM_TRUNCATION_LENGTH: usize = 1_000_000;
use crate::generated::flags::node_builder_flags::{
    USE_STRUCTURAL_FALLBACK, USE_TYPE_OF_FUNCTION, WRITE_CLASS_EXPRESSION_AS_TYPE_LITERAL as WRITE_CLASS_AS_LITERAL,
};
/// `defaultHoverMaximumTruncationLength`
pub(crate) const HOVER_TRUNCATION_LENGTH: usize = 500;

/// What a printed type node is, for the parentheses around it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shape {
    Atom,
    Query,
    Infer,
    Operator,
    Union,
    Intersection,
    Function,
    Conditional,
}

#[derive(Clone)]
pub(super) struct Printed {
    shape: Shape,
    text: Vec<u16>,
    /// The symbol behind a type name without type arguments, to tell apart two of one name.
    named: Option<(SymbolId, TypeId)>,
}

impl Printed {
    fn atom(text: Vec<u16>) -> Printed {
        Printed { shape: Shape::Atom, text, named: None }
    }

    fn word(word: &str) -> Printed {
        Printed::atom(utf16(word))
    }

    fn of(shape: Shape, text: Vec<u16>) -> Printed {
        Printed { shape, text, named: None }
    }

    fn wrapped(self, needed: bool) -> Vec<u16> {
        if !needed {
            return self.text;
        }
        let mut text = vec![u16::from(b'(')];
        text.extend(self.text);
        text.push(u16::from(b')'));
        text
    }

    /// As the element of an array, the object of an indexed access or an optional element.
    fn postfix_operand(self) -> Vec<u16> {
        let needed = self.shape != Shape::Atom;
        self.wrapped(needed)
    }

    /// As the operand of `keyof`, `readonly` or `unique`.
    fn operator_operand(self) -> Vec<u16> {
        let needed = matches!(self.shape, Shape::Union | Shape::Intersection | Shape::Function | Shape::Conditional);
        self.wrapped(needed)
    }

    /// As a member of a union node that is being made, which keeps a union inside it apart.
    fn constituent(self) -> Vec<u16> {
        let needed = matches!(self.shape, Shape::Union | Shape::Intersection | Shape::Function | Shape::Conditional);
        self.wrapped(needed)
    }

    fn union_member(self) -> Vec<u16> {
        let needed = matches!(self.shape, Shape::Intersection | Shape::Function | Shape::Conditional);
        self.wrapped(needed)
    }

    fn intersection_member(self) -> Vec<u16> {
        let needed = matches!(self.shape, Shape::Union | Shape::Function | Shape::Conditional);
        self.wrapped(needed)
    }
}

/// The parts of a signature, as written.
#[derive(Default)]
pub(crate) struct SignatureParts {
    pub type_parameters: Vec<Vec<u16>>,
    pub parameters: Vec<Vec<u16>>,
    pub result: Vec<u16>,
}

struct Builder {
    flags: u32,
    length: usize,
    truncating: bool,
    /// Note in the text where each node copied from the source stood, for a declaration map.
    mark: bool,
    /// Instantiation expression types whose written node is being reused.
    reusing: Vec<TypeId>,
    visited: HashSet<TypeId>,
    depth: HashMap<(u8, u32), u32>,
    /// The `infer` parameters of the conditional type whose `extends` type is being written.
    infer_parameters: Vec<TypeId>,
    /// The mapper of the instantiated signature being written.
    mapper: MapperId,
    /// Where the text is shown, when that is somewhere in a file.
    enclosing: Node,
    /// The containers whose type parameters have been written, once each (`typeParameterSymbolList`).
    written_parameters: HashSet<SymbolId>,
    /// The signature scope the builder is inside, 0 outside any (`fakeScopeForSignatureDeclaration`).
    scope: u32,
    /// The approximate length past which members are left out.
    limit: usize,
    /// Write object types with a member on each line.
    multiline: bool,
    /// Write an instantiated signature with its type arguments, not its type parameters.
    signature_type_arguments: bool,
    /// The properties of reverse mapped types being written, innermost last.
    reverse_mapped: Vec<SymbolId>,
    /// What a signature written apart came to.
    parts: Option<SignatureParts>,
}

fn join(parts: Vec<Vec<u16>>, separator: &str) -> Vec<u16> {
    let separator = utf16(separator);
    let mut text = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            text.extend_from_slice(&separator);
        }
        text.extend(part);
    }
    text
}

fn concat(parts: &[&[u16]]) -> Vec<u16> {
    let mut text = Vec::new();
    for part in parts {
        text.extend_from_slice(part);
    }
    text
}

/// `{ a; b; }`, or with each member indented on its own line.
fn object_literal(members: Vec<Vec<u16>>, multiline: bool) -> Vec<u16> {
    if !multiline {
        let mut text = utf16("{ ");
        for (i, member) in members.into_iter().enumerate() {
            // Nothing separates a member from the line a comment before it ended.
            if i > 0 && text.last() != Some(&10) {
                text.push(u16::from(b' '));
            }
            text.extend(member);
        }
        text.extend(utf16(" }"));
        return text;
    }
    let mut text = utf16("{");
    for member in members {
        text.extend(utf16("\n    "));
        for c in member {
            text.push(c);
            if c == u16::from(b'\n') {
                text.extend(utf16("    "));
            }
        }
    }
    text.extend(utf16("\n}"));
    text
}

/// A type literal with the line breaks its source had, members indented where one is broken.
fn object_literal_on_lines(members: Vec<Vec<u16>>, breaks: &[usize]) -> Vec<u16> {
    let gap = |text: &mut Vec<u16>, lines: usize, indent: &str| {
        if lines == 0 {
            text.push(32);
        } else {
            text.extend(std::iter::repeat_n(10u16, lines));
            text.extend(utf16(indent));
        }
    };
    let mut text = utf16("{");
    for (i, member) in members.into_iter().enumerate() {
        gap(&mut text, breaks[i], "    ");
        for c in member {
            text.push(c);
            if c == u16::from(b'\n') {
                text.extend(utf16("    "));
            }
        }
    }
    gap(&mut text, breaks.last().copied().unwrap_or(0), "");
    text.extend(utf16("}"));
    text
}

/// `canUsePropertyAccess`: whether a member name starts as a name does.
fn can_use_property_access(name: &[u16], language_version: u32) -> bool {
    let start = usize::from(name.first() == Some(&u16::from(b'#')));
    name.get(start).is_some_and(|&c| is_identifier_start(i32::from(c), language_version))
}

/// A string literal as the printer writes it without escaping what is not ASCII.
pub(crate) fn quoted(value: &[u16], quote: u16) -> Vec<u16> {
    let mut text = vec![quote];
    for (i, &c) in value.iter().enumerate() {
        match c {
            9 => text.extend(utf16("\\t")),
            11 => text.extend(utf16("\\v")),
            12 => text.extend(utf16("\\f")),
            8 => text.extend(utf16("\\b")),
            13 => text.extend(utf16("\\r")),
            10 => text.extend(utf16("\\n")),
            92 => text.extend(utf16("\\\\")),
            0 => {
                let digit = value.get(i + 1).is_some_and(|&n| (48..=57).contains(&n));
                text.extend(utf16(if digit { "\\x00" } else { "\\0" }));
            }
            0x2028 | 0x2029 | 0x85 => text.extend(utf16(&format!("\\u{c:04X}"))),
            c if c < 32 => text.extend(utf16(&format!("\\u{c:04X}"))),
            c if c == quote => {
                text.push(92);
                text.push(c);
            }
            c => text.push(c),
        }
    }
    text.push(quote);
    text
}

impl<'p> Checker<'p> {
    pub(crate) fn type_to_string(&mut self, t: TypeId) -> Vec<u16> {
        self.type_to_string_ex(t, Node::NONE, 0)
    }

    pub(crate) fn type_to_string_ex(&mut self, t: TypeId, enclosing: Node, format: u32) -> Vec<u16> {
        let format = if format == 0 { tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE | tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE } else { format };
        if t == self.intrinsics.unresolved {
            // The one type TypeScript writes with its comment.
            return utf16("/*unresolved*/ any");
        }
        let no_truncation = self.program.options.no_error_truncation || format & flags::NO_TRUNCATION != 0;
        let mut builder = Builder {
            flags: format | if no_truncation { flags::NO_TRUNCATION } else { 0 },
            length: 0,
            truncating: false,
            visited: HashSet::default(),
            depth: HashMap::default(),
            infer_parameters: Vec::new(),
            mapper: 0,
            enclosing,
            scope: 0,
            written_parameters: HashSet::default(),
            limit: MAXIMUM_TRUNCATION_LENGTH,
            multiline: false,
            signature_type_arguments: false,
            reverse_mapped: Vec::new(),
            mark: false,
            reusing: Vec::new(),
            parts: None,
        };
        let mut text = self.print_type(t, &mut builder).text;
        let limit = 2 * if no_truncation { NO_TRUNCATION_MAXIMUM_TRUNCATION_LENGTH } else { MAXIMUM_TRUNCATION_LENGTH };
        if text.len() >= limit {
            text.truncate(limit - 3);
            text.extend(utf16("..."));
        }
        text
    }

    /// [`Checker::type_to_node_string`], naming symbols as `enclosing` sees them.
    pub(crate) fn type_to_node_string_in(&mut self, t: TypeId, enclosing: Node) -> Vec<u16> {
        let before = std::mem::replace(&mut self.fix_comments, true);
        let printed = self.type_to_string_ex(t, enclosing, flags::NO_TRUNCATION);
        self.fix_comments = before;
        printed
    }

    /// `typeToTypeNode` printed on one line: cut off as a node, not as a string.
    pub(crate) fn type_to_node_string(&mut self, t: TypeId, format: u32) -> Vec<u16> {
        if t == self.intrinsics.unresolved {
            return utf16("/*unresolved*/ any");
        }
        let mut builder = self.help_builder(Node::NONE);
        builder.flags = format;
        self.print_type(t, &mut builder).text
    }

    /// `typeToTypeNode` from `enclosing` printed on one line.
    pub(crate) fn type_to_node_in(&mut self, t: TypeId, enclosing: Node, format: u32) -> Vec<u16> {
        if t == self.intrinsics.unresolved {
            return utf16("/*unresolved*/ any");
        }
        let mut builder = self.help_builder(enclosing);
        builder.flags = format;
        self.print_type(t, &mut builder).text
    }

    pub(crate) fn type_predicate_to_string(&mut self, predicate: &TypePredicate) -> Vec<u16> {
        self.type_predicate_to_node_string(predicate)
    }

    /// `typePredicateToTypePredicateNode` printed on one line.
    pub(crate) fn type_predicate_to_node_string(&mut self, predicate: &TypePredicate) -> Vec<u16> {
        let asserts = if matches!(predicate.kind, 2 | 3) { "asserts " } else { "" };
        let subject = if matches!(predicate.kind, 1 | 3) { self.atoms.get(predicate.parameter_name).to_vec() } else { utf16("this") };
        let mut text = concat(&[&utf16(asserts), &subject]);
        if let Some(t) = predicate.type_ {
            let format = tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE | tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE;
            text.extend(utf16(" is "));
            text.extend(self.type_to_node_string(t, format));
        }
        text
    }

    /// The builder behind a hover: written at `enclosing`, with object types on several lines.
    fn display_builder(&self, enclosing: Node) -> Builder {
        Builder {
            flags: tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE,
            length: 0,
            truncating: false,
            visited: HashSet::default(),
            depth: HashMap::default(),
            infer_parameters: Vec::new(),
            mapper: 0,
            enclosing,
            scope: 0,
            written_parameters: HashSet::default(),
            limit: self.display_limit,
            multiline: true,
            signature_type_arguments: false,
            reverse_mapped: Vec::new(),
            mark: false,
            reusing: Vec::new(),
            parts: None,
        }
    }

    /// The builder of a declaration file's types (`declarationEmitNodeBuilderFlags`): written
    /// at `enclosing`, whole, with object types on several lines.
    fn declaration_builder(&self, enclosing: Node) -> Builder {
        let mut builder = self.display_builder(enclosing);
        builder.flags = flags::NO_TRUNCATION | USE_STRUCTURAL_FALLBACK | WRITE_CLASS_AS_LITERAL | USE_TYPE_OF_FUNCTION;
        builder.limit = NO_TRUNCATION_MAXIMUM_TRUNCATION_LENGTH;
        let options = &self.program.options;
        builder.mark = self.declaring.is_some()
            && !self.writing_fix
            && (options.text("declarationMap").is_some() || options.text("inlineSourceMap").is_some());
        builder
    }

    /// The type of a declaration as its declaration file writes it.
    pub(crate) fn declaration_type_text(&mut self, t: TypeId, enclosing: Node, unique: bool) -> Vec<u16> {
        let mut builder = self.declaration_builder(enclosing);
        if unique {
            builder.flags |= tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE;
        }
        let text = self.print_type(t, &mut builder).text;
        if builder.truncating {
            self.cannot_be_declared(Problem::Truncation);
        }
        text
    }

    /// The type of a symbol as the declaration file of a JavaScript file writes it
    /// (`serializeTypeForDeclaration`): as written where it can be.
    pub(crate) fn declaration_symbol_type_text(&mut self, symbol: SymbolId, t: TypeId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.declaration_builder(enclosing);
        if self.flags(t) & tf::UNIQUE_ES_SYMBOL != 0 && self.ty(t).symbol == symbol {
            builder.flags |= tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE;
        }
        let mut declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() {
            let declarations = self.symbol(symbol).declarations.clone();
            declaration = declarations
                .iter()
                .copied()
                .find(|&d| self.get_effective_type_annotation_node(d).is_some())
                .or_else(|| declarations.first().copied())
                .unwrap_or(Node::NONE);
        }
        let written = if declaration.is_some() && !matches!(self.kind(declaration), k::GET_ACCESSOR | k::SET_ACCESSOR | k::FUNCTION_DECLARATION | k::CLASS_DECLARATION) {
            self.get_effective_type_annotation_node(declaration)
        } else {
            Node::NONE
        };
        // A literal that gives a constant its type keeps its place.
        if written.is_none() && declaration.is_some() && matches!(self.kind(declaration), k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION) {
            let initializer = self.initializer(declaration);
            if initializer.is_some()
                && matches!(self.kind(initializer), k::NUMERIC_LITERAL | k::STRING_LITERAL | k::BIG_INT_LITERAL | k::TRUE_KEYWORD | k::FALSE_KEYWORD)
                && self.flags(t) & tf::LITERAL != 0
            {
                let text = self.print_type(t, &mut builder).text;
                return self.marked(initializer, text, &builder);
            }
            // A negative number keeps the places of the sign and of the number.
            if initializer.is_some()
                && self.kind(initializer) == k::PREFIX_UNARY_EXPRESSION
                && matches!(self.kind(self.child(initializer, F::Operand)), k::NUMERIC_LITERAL | k::BIG_INT_LITERAL)
                && self.flags(t) & tf::LITERAL != 0
            {
                let text = self.print_type(t, &mut builder).text;
                if text.first() == Some(&u16::from(b'-')) {
                    let operand = self.child(initializer, F::Operand);
                    let number = self.marked(operand, text[1..].to_vec(), &builder);
                    return self.marked(initializer, concat(&[&utf16("-"), &number]), &builder);
                }
                return text;
            }
        }
        let reused = if written.is_some() {
            self.reuse_annotation(declaration, written, t, false, &mut builder)
        } else if declaration.is_some() {
            self.reuse_asserted_type(declaration, t, &mut builder)
        } else {
            None
        };
        match reused {
            Some(reused) => reused.text,
            None => self.print_type(t, &mut builder).text,
        }
    }

    /// The type of an accessor, as whichever of the pair wrote one
    /// (`serializeTypeOfAccessor`).
    pub(crate) fn declaration_accessor_type_text(&mut self, accessor: Node, t: TypeId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.declaration_builder(enclosing);
        let symbol = self.get_symbol_of_declaration(accessor);
        let other = if self.kind(accessor) == k::GET_ACCESSOR { k::SET_ACCESSOR } else { k::GET_ACCESSOR };
        let pair = [accessor, self.get_declaration_of_kind(symbol, other)];
        for declaration in pair {
            if declaration.is_none() {
                continue;
            }
            let written = if self.kind(declaration) == k::GET_ACCESSOR {
                self.get_effective_return_type_node(declaration)
            } else {
                match self.elements(declaration, F::Parameters).first().copied() {
                    Some(parameter) => self.get_effective_type_annotation_node(parameter),
                    None => Node::NONE,
                }
            };
            if written.is_some() {
                if let Some(reused) = self.reuse_annotation(declaration, written, t, false, &mut builder) {
                    return reused.text;
                }
                break;
            }
        }
        self.print_type(t, &mut builder).text
    }

    pub(crate) fn declaration_signature_parts(&mut self, signature: SignatureId, enclosing: Node) -> SignatureParts {
        let mut builder = self.declaration_builder(enclosing);
        self.print_signature(signature, SignatureShape::Parts, &mut builder);
        builder.parts.take().unwrap_or_default()
    }

    pub(crate) fn declaration_type_parameter_text(&mut self, t: TypeId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.declaration_builder(enclosing);
        self.print_type_parameter(t, &mut builder)
    }

    /// What a type alias is, written out and not by its own name (`InTypeAlias`).
    pub(crate) fn declaration_alias_body_text(&mut self, t: TypeId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.declaration_builder(enclosing);
        builder.flags |= tff::IN_TYPE_ALIAS;
        self.print_type(t, &mut builder).text
    }

    pub(crate) fn declaration_index_text(&mut self, info: IndexInfoId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.declaration_builder(enclosing);
        self.print_index_signature(info, &mut builder, false)
    }

    pub(crate) fn declaration_property_name(&mut self, property: SymbolId, enclosing: Node) -> Vec<u16> {
        self.print_property_name(property, enclosing)
    }

    /// `symbolToName` of a symbol in a declaration file.
    pub(crate) fn declaration_symbol_text(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> Vec<u16> {
        if let Some(tracked) = self.tracked_symbols.as_mut() {
            tracked.push(Tracked::Symbol(symbol, meaning));
        }
        self.symbol_to_display(symbol, enclosing, meaning)
    }

    /// The return type, or type predicate, of a signature as a declaration file writes it.
    pub(crate) fn declaration_return_text(&mut self, signature: SignatureId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.declaration_builder(enclosing);
        match self.get_type_predicate_of_signature(signature) {
            Some(predicate) => {
                let asserts = if matches!(predicate.kind, 2 | 3) { "asserts " } else { "" };
                let subject = if matches!(predicate.kind, 1 | 3) { self.atoms.get(predicate.parameter_name).to_vec() } else { utf16("this") };
                let mut text = concat(&[&utf16(asserts), &subject]);
                if let Some(t) = predicate.type_ {
                    text.extend(utf16(" is "));
                    text.extend(self.print_type(t, &mut builder).text);
                }
                text
            }
            None => {
                let returned = self.get_return_type_of_signature(signature);
                self.print_type(returned, &mut builder).text
            }
        }
    }

    /// A written type node kept as it is, where it can stand at `enclosing`.
    pub(crate) fn declaration_reused_text(&mut self, node: Node, enclosing: Node) -> Option<Vec<u16>> {
        let mut builder = self.declaration_builder(enclosing);
        self.try_reuse_type_node(node, &mut builder).map(|p| p.text)
    }

    /// `typeToDisplayParts`, as text.
    pub(crate) fn type_to_display(&mut self, t: TypeId, enclosing: Node, format: u32) -> Vec<u16> {
        if t == self.intrinsics.unresolved {
            return utf16("/*unresolved*/ any");
        }
        let mut builder = self.display_builder(enclosing);
        builder.flags |= format;
        let text = self.print_type(t, &mut builder).text;
        self.cut_display(text)
    }

    /// `getDisplayPartWriter`: past ten times the limit no more pieces are written, and the
    /// text ends in `...`.
    fn cut_display(&self, mut text: Vec<u16>) -> Vec<u16> {
        let most = self.display_limit * 10;
        if text.len() <= most {
            return text;
        }
        // A piece is written while what came before it is within the limit, and a line's
        // indentation together with the piece after it.
        let mut scanner = Scanner::new(&text, self.program.options.emit_script_target(), false);
        scanner.skip_trivia = false;
        let mut end = 0;
        let mut line_start = true;
        let mut indented = false;
        while end <= most || indented {
            let kind = scanner.scan();
            if kind == k::END_OF_FILE_TOKEN {
                break;
            }
            indented = line_start && kind == k::WHITESPACE_TRIVIA;
            line_start = kind == k::NEW_LINE_TRIVIA;
            end = scanner.pos;
        }
        text.truncate(end);
        if text.last().is_some_and(|&c| !matches!(c, 9 | 10 | 13 | 32)) {
            text.push(u16::from(b' '));
        }
        text.extend(utf16("..."));
        text
    }

    /// `signatureToDisplayParts`, as text.
    pub(crate) fn signature_to_display(&mut self, signature: SignatureId, enclosing: Node, arrow: bool) -> Vec<u16> {
        let mut builder = self.display_builder(enclosing);
        builder.flags |= crate::generated::flags::node_builder_flags::WRITE_TYPE_PARAMETERS_IN_QUALIFIED_NAME;
        builder.signature_type_arguments = true;
        // TypeScript writes construct signatures here as call signatures too.
        let shape = if arrow { SignatureShape::FunctionType } else { SignatureShape::Call };
        let mut text = self.print_signature(signature, shape, &mut builder).text;
        if !arrow && text.last() == Some(&u16::from(b';')) {
            text.pop();
        }
        self.cut_display(text)
    }

    /// The type parameters of a class, interface or type alias, as `<T, U = V>`.
    pub(crate) fn type_parameters_to_display(&mut self, parameters: &[TypeId], enclosing: Node) -> Vec<u16> {
        if parameters.is_empty() {
            return Vec::new();
        }
        let mut builder = self.display_builder(enclosing);
        builder.multiline = false;
        // `symbolToTypeParameterDeclarations` cuts off like an error.
        builder.limit = MAXIMUM_TRUNCATION_LENGTH;
        let printed: Vec<Vec<u16>> = parameters.iter().map(|&p| self.print_type_parameter(p, &mut builder)).collect();
        concat(&[&utf16("<"), &join(printed, ", "), &utf16(">")])
    }

    /// One type parameter with its constraint and default.
    pub(crate) fn type_parameter_to_display(&mut self, parameter: TypeId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.display_builder(enclosing);
        builder.multiline = false;
        self.print_type_parameter(parameter, &mut builder)
    }

    /// The builder of a node made for signature help: on one line, and cut off like an error.
    fn help_builder(&self, enclosing: Node) -> Builder {
        let mut builder = self.display_builder(enclosing);
        builder.multiline = false;
        builder.limit = MAXIMUM_TRUNCATION_LENGTH;
        builder
    }

    /// A type parameter as signature help writes it.
    pub(crate) fn help_type_parameter(&mut self, parameter: TypeId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.help_builder(enclosing);
        self.print_type_parameter(parameter, &mut builder)
    }

    /// The parameters of a signature as signature help writes them, one list for each way a rest
    /// parameter of a union of tuples spreads out.
    pub(crate) fn help_parameter_lists(&mut self, signature: SignatureId, enclosing: Node) -> Vec<Vec<ShownParameter>> {
        let lists = self.expanded_parameter_lists(signature, false);
        lists
            .into_iter()
            .map(|list| list.into_iter().map(|parameter| self.shown_parameter(parameter, enclosing)).collect())
            .collect()
    }

    /// The `this` parameter of a signature, as signature help writes it.
    pub(crate) fn help_this_parameter(&mut self, signature: SignatureId, enclosing: Node) -> Option<ShownParameter> {
        let this_parameter = self.signatures[signature as usize].this_parameter;
        (this_parameter != 0).then(|| self.shown_parameter(Parameter::Symbol(this_parameter), enclosing))
    }

    fn shown_parameter(&mut self, parameter: Parameter, enclosing: Node) -> ShownParameter {
        let (symbol, rest) = match &parameter {
            Parameter::Symbol(symbol) => (*symbol, self.get_check_flags(*symbol) & cf::REST_PARAMETER != 0),
            Parameter::Element { rest, .. } => (0, *rest),
        };
        let mut builder = self.help_builder(enclosing);
        let label = self.print_parameter(parameter, &mut builder);
        ShownParameter { label, symbol, rest }
    }

    /// What follows the parameters of a signature: its return type or type predicate.
    pub(crate) fn help_return_type(&mut self, signature: SignatureId, enclosing: Node) -> Vec<u16> {
        let mut builder = self.help_builder(enclosing);
        let text = match self.get_type_predicate_of_signature(signature) {
            Some(predicate) => {
                let asserts = if matches!(predicate.kind, 2 | 3) { "asserts " } else { "" };
                let subject = if matches!(predicate.kind, 1 | 3) { self.atoms.get(predicate.parameter_name).to_vec() } else { utf16("this") };
                let mut text = concat(&[&utf16(asserts), &subject]);
                if let Some(t) = predicate.type_ {
                    text.extend(utf16(" is "));
                    text.extend(self.print_type(t, &mut builder).text);
                }
                text
            }
            None => {
                let returned = self.get_return_type_of_signature(signature);
                self.print_type(returned, &mut builder).text
            }
        };
        concat(&[&utf16(": "), &text])
    }

    /// `symbolToDisplayParts`, as text.
    pub(crate) fn symbol_to_display(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> Vec<u16> {
        self.symbol_to_display_with(symbol, enclosing, meaning, true)
    }

    /// The same without `UseOnlyExternalAliasing`: any alias may name the symbol.
    pub(crate) fn symbol_to_display_through_aliases(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> Vec<u16> {
        self.symbol_to_display_with(symbol, enclosing, meaning, false)
    }

    /// The same without `WriteTypeParametersOrArguments`: no container shows its type
    /// parameters.
    pub(crate) fn symbol_to_display_without_arguments(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> Vec<u16> {
        self.without_container_arguments = true;
        let text = self.symbol_to_display_with(symbol, enclosing, meaning, true);
        self.without_container_arguments = false;
        text
    }

    fn symbol_to_display_with(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32, external_only: bool) -> Vec<u16> {
        self.external_aliases_only = external_only;
        let chain = self.symbol_chain(symbol, enclosing, meaning);
        let mut names = Vec::new();
        for (i, &s) in chain.iter().enumerate() {
            let mut name = self.symbol_name_as_written(s);
            // A module a chain starts at is written as its quoted name.
            if i == 0 {
                if let Some(specifier) = self.module_specifier_of(s) {
                    name = quoted(&specifier, 34);
                }
            }
            names.push(name);
        }
        // A generic container of the name keeps its type parameters. TypeScript writes the chain
        // from its end, so those of a container are measured with what follows it.
        let mut length = 0;
        for i in (0..chain.len()).rev() {
            let written = names[i].len();
            if let Some(&next) = chain.get(i + 1).filter(|_| !self.without_container_arguments) {
                let arguments;
                (arguments, length) = self.container_type_arguments(chain[i], next, enclosing, length);
                names[i].extend(arguments);
            }
            length += 1 + written;
        }
        // The type arguments of a container are named the same way.
        self.external_aliases_only = false;
        let mut text = Vec::new();
        for (i, name) in names.into_iter().enumerate() {
            if i == 0 {
                text = name;
            } else if can_use_property_access(&name, self.program.options.emit_script_target()) {
                text.push(u16::from(b'.'));
                text.extend(name);
            } else {
                // A member that is not a name is reached by its index.
                let inner = if name.first() == Some(&u16::from(b'[')) { &name[1..name.len() - 1] } else { &name[..] };
                text.push(u16::from(b'['));
                text.extend_from_slice(inner);
                text.push(u16::from(b']'));
            }
        }
        text
    }

    /// `lookupTypeParameterNodes`: the text, and the approximate length after it.
    fn container_type_arguments(&mut self, container: SymbolId, next: SymbolId, enclosing: Node, length: usize) -> (Vec<u16>, usize) {
        let target = if self.symbol(container).flags & sf::ALIAS != 0 { self.resolve_alias(container) } else { container };
        if self.symbol(target).flags & (sf::CLASS | sf::INTERFACE | sf::TYPE_ALIAS) == 0 {
            return (Vec::new(), length);
        }
        let Some(parameters) = self.get_local_type_parameters_of_class_or_interface_or_type_alias(target) else {
            return (Vec::new(), length);
        };
        if self.get_check_flags(next) & cf::INSTANTIATED != 0 {
            let mapper = self.links(next).mapper;
            let mut builder = self.display_builder(enclosing);
            // A symbol's name is written on one line, and cut off like an error.
            builder.multiline = false;
            builder.limit = MAXIMUM_TRUNCATION_LENGTH;
            builder.length = length;
            builder.flags |= crate::generated::flags::node_builder_flags::WRITE_TYPE_PARAMETERS_IN_QUALIFIED_NAME;
            // `mapToTypeNodes`
            let count = parameters.len();
            let mut printed = Vec::new();
            if self.truncation_reached(&mut builder) {
                printed.push(utf16("..."));
            } else {
                for (i, &parameter) in parameters.iter().enumerate() {
                    if self.truncation_reached(&mut builder) && i + 3 < count {
                        printed.push(utf16(&format!("... {} more ...", count - i - 1)));
                        let argument = self.instantiate_type(parameters[count - 1], mapper);
                        printed.push(self.print_type(argument, &mut builder).text);
                        break;
                    }
                    builder.length += 2;
                    let argument = self.instantiate_type(parameter, mapper);
                    printed.push(self.print_type(argument, &mut builder).text);
                }
            }
            return (concat(&[&utf16("<"), &join(printed, ", "), &utf16(">")]), builder.length);
        }
        // `typeParametersToTypeParameterDeclarations` reads the symbol itself: an import of a
        // generic declaration writes none.
        if self.symbol(container).flags & (sf::CLASS | sf::INTERFACE | sf::TYPE_ALIAS) == 0 {
            return (Vec::new(), length);
        }
        (self.type_parameters_to_display(&parameters, enclosing), length)
    }

    /// `signatureToString` of a call signature, or of a construct signature.
    pub(crate) fn signature_to_string(&mut self, signature: SignatureId, construct: bool) -> Vec<u16> {
        let mut builder = Builder {
            flags: tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE | tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE | crate::generated::flags::node_builder_flags::WRITE_TYPE_PARAMETERS_IN_QUALIFIED_NAME,
            length: 0,
            truncating: false,
            visited: HashSet::default(),
            depth: HashMap::default(),
            infer_parameters: Vec::new(),
            mapper: 0,
            enclosing: Node::NONE,
            scope: 0,
            written_parameters: HashSet::default(),
            limit: MAXIMUM_TRUNCATION_LENGTH,
            multiline: false,
            signature_type_arguments: false,
            reverse_mapped: Vec::new(),
            mark: false,
            reusing: Vec::new(),
            parts: None,
        };
        let shape = if construct { SignatureShape::Construct } else { SignatureShape::Call };
        let mut text = self.print_signature(signature, shape, &mut builder).text;
        if text.last() == Some(&u16::from(b';')) {
            text.pop();
        }
        text
    }

    fn truncation_reached(&mut self, builder: &mut Builder) -> bool {
        if !builder.truncating {
            let limit = if builder.flags & flags::NO_TRUNCATION != 0 {
                NO_TRUNCATION_MAXIMUM_TRUNCATION_LENGTH
            } else {
                builder.limit
            };
            builder.truncating = builder.length > limit;
        }
        builder.truncating
    }

    fn elided(&mut self, builder: &mut Builder) -> Printed {
        builder.length += 3;
        if builder.flags & flags::NO_TRUNCATION != 0 {
            return Printed::word("/*elided*/ any");
        }
        Printed::word("...")
    }

    fn print_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let saved = builder.flags;
        let printed = self.print_type_worker(t, builder);
        builder.flags = saved;
        printed
    }

    fn print_type_worker(&mut self, mut t: TypeId, builder: &mut Builder) -> Printed {
        // `InTypeAlias` is for the type asked for alone.
        let in_type_alias = builder.flags & tff::IN_TYPE_ALIAS != 0;
        builder.flags &= !tff::IN_TYPE_ALIAS;
        if builder.flags & tff::NO_TYPE_REDUCTION == 0 {
            t = self.get_reduced_type(t);
        }
        let type_flags = self.flags(t);
        let keyword = |builder: &mut Builder, word: &str, length: usize| {
            builder.length += length;
            Printed::word(word)
        };
        if type_flags & tf::ANY != 0 {
            if let Some(alias) = self.ty(t).alias.clone() {
                let arguments = self.print_types(alias.type_arguments.as_deref().unwrap_or(&[]), builder, false);
                return Printed::atom(self.entity_name_with_arguments(alias.symbol, arguments));
            }
            return keyword(builder, if t == self.intrinsics.intrinsic_marker { "intrinsic" } else { "any" }, 3);
        }
        if type_flags & tf::UNKNOWN != 0 {
            return Printed::word("unknown");
        }
        if type_flags & tf::STRING != 0 {
            return keyword(builder, "string", 6);
        }
        if type_flags & tf::NUMBER != 0 {
            return keyword(builder, "number", 6);
        }
        if type_flags & tf::BIG_INT != 0 {
            return keyword(builder, "bigint", 6);
        }
        if type_flags & tf::BOOLEAN != 0 && self.ty(t).alias.is_none() {
            return keyword(builder, "boolean", 7);
        }
        if type_flags & tf::ENUM_LIKE != 0 {
            let symbol = self.ty(t).symbol;
            if self.symbol(symbol).flags & sf::ENUM_MEMBER != 0 {
                let parent = self.get_parent_of_symbol(symbol);
                let parent_name = self.print_symbol(parent, builder, sf::TYPE, None);
                if self.get_declared_type_of_symbol(parent) == t {
                    return parent_name;
                }
                let member = self.symbol_name(symbol);
                if is_identifier_text(&member, 1) {
                    return Printed::atom(concat(&[&parent_name.text, &utf16("."), &member]));
                }
                let query = concat(&[&utf16("(typeof "), &parent_name.text, &utf16(")")]);
                return Printed::atom(concat(&[&query, &utf16("["), &quoted(&member, 34), &utf16("]")]));
            }
            return self.print_symbol(symbol, builder, sf::TYPE, None);
        }
        if type_flags & (tf::STRING_LITERAL | tf::NUMBER_LITERAL | tf::BIG_INT_LITERAL) != 0 {
            let value = match &self.ty(t).data {
                TypeData::Literal { value, .. } => value.clone(),
                _ => unreachable!("a literal type without a value"),
            };
            let text = match value {
                LiteralValue::String(atom) => {
                    let value = self.atoms.get(atom).to_vec();
                    builder.length += value.len() + 2;
                    quoted(&value, 34)
                }
                LiteralValue::Number(number) => {
                    let text = number_to_string(number);
                    builder.length += text.len();
                    text
                }
                LiteralValue::BigInt(negative, atom) => {
                    let mut text = if negative { utf16("-") } else { Vec::new() };
                    text.extend_from_slice(self.atoms.get(atom));
                    text.push(u16::from(b'n'));
                    builder.length += text.len();
                    text
                }
            };
            return Printed::atom(text);
        }
        if type_flags & tf::BOOLEAN_LITERAL != 0 {
            let value = t == self.intrinsics.true_ || t == self.intrinsics.regular_true;
            let word = if value { "true" } else { "false" };
            return keyword(builder, word, word.len());
        }
        if type_flags & tf::UNIQUE_ES_SYMBOL != 0 {
            if builder.flags & tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE == 0 {
                let symbol = self.ty(t).symbol;
                if symbol != 0 && self.is_value_symbol_accessible(symbol, builder.enclosing, 0) {
                    builder.length += 6;
                    return self.print_symbol(symbol, builder, sf::VALUE, None);
                }
                self.cannot_be_declared(Problem::UniqueSymbol);
            }
            builder.length += 13;
            return Printed::of(Shape::Operator, utf16("unique symbol"));
        }
        if type_flags & tf::VOID != 0 {
            return keyword(builder, "void", 4);
        }
        if type_flags & tf::UNDEFINED != 0 {
            return keyword(builder, "undefined", 9);
        }
        if type_flags & tf::NULL != 0 {
            return keyword(builder, "null", 4);
        }
        if type_flags & tf::NEVER != 0 {
            return keyword(builder, "never", 5);
        }
        if type_flags & tf::ES_SYMBOL != 0 {
            return keyword(builder, "symbol", 6);
        }
        if type_flags & tf::NON_PRIMITIVE != 0 {
            return keyword(builder, "object", 6);
        }
        if type_flags & tf::TYPE_PARAMETER != 0 && self.type_parameter(t).is_this_type {
            if builder.flags & (1 << 22) != 0 {
                self.cannot_be_declared(Problem::This);
            }
            return keyword(builder, "this", 4);
        }
        if type_flags & tf::TYPE_PARAMETER != 0 && builder.infer_parameters.contains(&t) {
            return self.print_infer_type(t, builder);
        }
        if let Some(alias) = self.ty(t).alias.clone().filter(|_| !in_type_alias) {
            let arguments = self.print_types(alias.type_arguments.as_deref().unwrap_or(&[]), builder, false);
            if arguments.len() == 1 && self.ty(self.global_array_type).symbol == alias.symbol {
                let element = arguments.into_iter().next().expect("one argument").postfix_operand();
                return Printed::atom(concat(&[&element, &utf16("[]")]));
            }
            let arguments = (!arguments.is_empty()).then_some(arguments);
            return self.print_symbol(alias.symbol, builder, sf::TYPE, arguments);
        }
        let object_flags_ = self.object_flags(t);
        if object_flags_ & of::REFERENCE != 0 {
            if builder.flags & WRITE_CLASS_AS_LITERAL != 0 && self.is_hidden_class(self.ty(t).symbol, builder.enclosing) {
                return self.print_anonymous_type(t, builder);
            }
            if self.object(t).node.is_some() {
                return self.visit_and_transform(t, builder, |c, t, b| c.print_type_reference(t, b));
            }
            return self.print_type_reference(t, builder);
        }
        if type_flags & tf::TYPE_PARAMETER != 0 || object_flags_ & of::CLASS_OR_INTERFACE != 0 {
            let symbol = self.ty(t).symbol;
            if symbol != 0 {
                let mut printed = self.print_symbol(symbol, builder, sf::TYPE, None);
                if type_flags & tf::TYPE_PARAMETER != 0 {
                    if let Some((_, named)) = &mut printed.named {
                        *named = t;
                    }
                }
                return printed;
            }
            let lower = t == self.intrinsics.marker_sub_for_check;
            if (lower || t == self.intrinsics.marker_super_for_check) && self.variance_type_parameter != 0 {
                let symbol = self.ty(self.variance_type_parameter).symbol;
                let mut text = utf16(if lower { "sub-" } else { "super-" });
                text.extend(self.symbol_name(symbol));
                builder.length += text.len();
                return Printed::atom(text);
            }
            return Printed::word("?");
        }
        if type_flags & tf::UNION != 0 {
            let origin = match &self.ty(t).data {
                TypeData::Union(u) => u.origin,
                _ => 0,
            };
            if origin != 0 {
                t = origin;
            }
        }
        let type_flags = self.flags(t);
        if type_flags & tf::UNION_OR_INTERSECTION != 0 {
            let types = if type_flags & tf::UNION != 0 { self.format_union_types(&self.types_of(t)) } else { self.types_of(t) };
            if types.len() == 1 {
                return self.print_type(types[0], builder);
            }
            let printed = self.print_types(&types, builder, true);
            return if type_flags & tf::UNION != 0 {
                Printed::of(Shape::Union, join(printed.into_iter().map(Printed::union_member).collect(), " | "))
            } else {
                Printed::of(Shape::Intersection, join(printed.into_iter().map(Printed::intersection_member).collect(), " & "))
            };
        }
        let object_flags_ = self.object_flags(t);
        if object_flags_ & (of::ANONYMOUS | of::MAPPED) != 0 {
            return self.print_anonymous_type(t, builder);
        }
        if type_flags & tf::INDEX != 0 {
            let target = match self.ty(t).data {
                TypeData::Index { type_, .. } => type_,
                _ => 0,
            };
            builder.length += 6;
            let operand = self.print_type(target, builder).operator_operand();
            return Printed::of(Shape::Operator, concat(&[&utf16("keyof "), &operand]));
        }
        if type_flags & tf::TEMPLATE_LITERAL != 0 {
            let (texts, types) = match &self.ty(t).data {
                TypeData::TemplateLiteral { texts, types } => (texts.clone(), types.clone()),
                _ => unreachable!("a template literal type without spans"),
            };
            let mut text = utf16("`");
            text.extend(self.template_text(texts[0]));
            for (i, &span) in types.iter().enumerate() {
                text.extend(utf16("${"));
                text.extend(self.print_type(span, builder).text);
                text.push(u16::from(b'}'));
                text.extend(self.template_text(texts[i + 1]));
            }
            text.push(u16::from(b'`'));
            builder.length += 2;
            return Printed::atom(text);
        }
        if type_flags & tf::STRING_MAPPING != 0 {
            let target = match self.ty(t).data {
                TypeData::StringMapping { type_ } => type_,
                _ => 0,
            };
            let symbol = self.ty(t).symbol;
            let argument = self.print_type(target, builder);
            return self.print_symbol(symbol, builder, sf::TYPE, Some(vec![argument]));
        }
        if type_flags & tf::INDEXED_ACCESS != 0 {
            let (object, index) = match self.ty(t).data {
                TypeData::IndexedAccess { object_type, index_type, .. } => (object_type, index_type),
                _ => (0, 0),
            };
            let object = self.print_type(object, builder).postfix_operand();
            let index = self.print_type(index, builder).text;
            builder.length += 2;
            return Printed::atom(concat(&[&object, &utf16("["), &index, &utf16("]")]));
        }
        if type_flags & tf::CONDITIONAL != 0 {
            return self.visit_and_transform(t, builder, |c, t, b| c.print_conditional_type(t, b));
        }
        if type_flags & tf::SUBSTITUTION != 0 {
            return self.print_substitution_type(t, builder);
        }
        self.unported("printing this type")
    }

    fn template_text(&self, atom: ferroedit_ts_syntax::ast::Atom) -> Vec<u16> {
        let text = self.atoms.get(atom);
        let mut escaped = quoted(text, 96);
        escaped.pop();
        escaped.remove(0);
        escaped
    }

    fn format_union_types(&mut self, types: &[TypeId]) -> Vec<TypeId> {
        let mut result = Vec::new();
        let mut all = 0;
        let mut i = 0;
        while i < types.len() {
            let t = types[i];
            let type_flags = self.flags(t);
            all |= type_flags;
            if type_flags & tf::NULLABLE == 0 {
                if type_flags & (tf::BOOLEAN_LITERAL | tf::ENUM_LIKE) != 0 {
                    let base = if type_flags & tf::BOOLEAN_LITERAL != 0 {
                        self.intrinsics.boolean
                    } else {
                        self.get_base_type_of_enum_like_type(t)
                    };
                    if self.flags(base) & tf::UNION != 0 {
                        let members = self.types_of(base);
                        let count = members.len();
                        if i + count <= types.len()
                            && self.get_regular_type_of_literal_type(types[i + count - 1])
                                == self.get_regular_type_of_literal_type(members[count - 1])
                        {
                            result.push(base);
                            i += count;
                            continue;
                        }
                    }
                }
                result.push(t);
            }
            i += 1;
        }
        if all & tf::NULL != 0 {
            result.push(self.intrinsics.null);
        }
        if all & tf::UNDEFINED != 0 {
            result.push(self.intrinsics.undefined);
        }
        result
    }

    fn print_types(&mut self, types: &[TypeId], builder: &mut Builder, bare_list: bool) -> Vec<Printed> {
        if types.is_empty() {
            return Vec::new();
        }
        if self.truncation_reached(builder) {
            if !bare_list {
                return vec![Printed::word("...")];
            } else if types.len() > 2 {
                let first = self.print_type(types[0], builder);
                let more = Printed::word(&format!("... {} more ...", types.len() - 2));
                let last = self.print_type(types[types.len() - 1], builder);
                return vec![first, more, last];
            }
        }
        let mut result: Vec<Printed> = Vec::new();
        let mut sources: Vec<TypeId> = Vec::new();
        for (i, &t) in types.iter().enumerate() {
            if self.truncation_reached(builder) && i + 3 < types.len() - 1 {
                result.push(Printed::word(&format!("... {} more ...", types.len() - (i + 1))));
                sources.push(0);
                result.push(self.print_type(types[types.len() - 1], builder));
                sources.push(types[types.len() - 1]);
                break;
            }
            builder.length += 2;
            result.push(self.print_type(t, builder));
            sources.push(t);
        }
        if builder.flags & flags::USE_FULLY_QUALIFIED_TYPE == 0 {
            // Two different types printed by the same name are printed again, fully qualified.
            let collides = |a: &Printed, b: &Printed| a.named.is_some() && b.named.is_some() && a.text == b.text && a.named != b.named;
            let repeat: Vec<usize> =
                (0..result.len()).filter(|&i| (0..result.len()).any(|j| collides(&result[i], &result[j]))).collect();
            if !repeat.is_empty() {
                let saved = builder.flags;
                builder.flags |= flags::USE_FULLY_QUALIFIED_TYPE;
                for i in repeat {
                    result[i] = self.print_type(sources[i], builder);
                }
                builder.flags = saved;
            }
        }
        result
    }

    fn visit_and_transform(
        &mut self,
        t: TypeId,
        builder: &mut Builder,
        transform: fn(&mut Checker<'p>, TypeId, &mut Builder) -> Printed,
    ) -> Printed {
        let object_flags_ = self.object_flags(t);
        let symbol = self.ty(t).symbol;
        let id = if object_flags_ & of::REFERENCE != 0 && self.object(t).node.is_some() {
            Some((1, self.object(t).node.id))
        } else if self.flags(t) & tf::CONDITIONAL != 0 {
            Some((1, self.conditional_root(t).node.id))
        } else if symbol != 0 {
            let constructor = object_flags_ & of::ANONYMOUS != 0 && self.symbol(symbol).flags & sf::CLASS != 0;
            Some((if constructor { 2 } else { 3 }, symbol))
        } else {
            None
        };
        // What was written for a type at a place is written again as it stood there, with its
        // length and whether it was cut off (`serializedTypes`).
        let key = builder.enclosing.is_some().then_some((
            builder.enclosing,
            builder.scope,
            t,
            builder.flags | if self.external_aliases_only { crate::generated::flags::node_builder_flags::USE_ONLY_EXTERNAL_ALIASING } else { 0 },
            (builder.multiline, self.keep_source_lines, self.writing_fix || builder.mark, self.fix_comments),
        ));
        let kept = key.filter(|_| self.tracked_symbols.is_none());
        if let Some((printed, truncating, added)) = kept.and_then(|key| self.serialized_types.get(&key)) {
            let printed = printed.clone();
            builder.truncating |= *truncating;
            builder.length += *added;
            return printed;
        }
        let mut depth = 0;
        if let Some(id) = id {
            depth = builder.depth.get(&id).copied().unwrap_or(0);
            if depth > 10 {
                return self.elided(builder);
            }
            builder.depth.insert(id, depth + 1);
        }
        builder.visited.insert(t);
        let start = builder.length;
        let result = transform(self, t, builder);
        if let Some(key) = key {
            self.serialized_types.insert(key, (result.clone(), builder.truncating, builder.length - start));
        }
        builder.visited.remove(&t);
        if let Some(id) = id {
            builder.depth.insert(id, depth);
        }
        result
    }

    fn print_type_reference(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let mut arguments = self.get_type_arguments(t).to_vec();
        let target = self.object(t).target;
        if target == self.global_array_type || target == self.global_readonly_array_type {
            if builder.flags & flags::WRITE_ARRAY_AS_GENERIC_TYPE != 0 {
                let argument = self.print_type(arguments[0], builder).text;
                let name = if target == self.global_array_type { "Array" } else { "ReadonlyArray" };
                return Printed::atom(concat(&[&utf16(name), &utf16("<"), &argument, &utf16(">")]));
            }
            let element = self.print_type(arguments[0], builder).postfix_operand();
            let array = concat(&[&element, &utf16("[]")]);
            return if target == self.global_array_type {
                Printed::atom(array)
            } else {
                Printed::of(Shape::Operator, concat(&[&utf16("readonly "), &array]))
            };
        }
        if self.object_flags(target) & of::TUPLE != 0 {
            return self.print_tuple(t, target, arguments, builder);
        }
        let outer: Vec<TypeId> = self.object(target).outer_type_parameters.as_ref().map(|p| p.to_vec()).unwrap_or_default();
        let mut i = 0;
        let mut prefix: Option<Vec<u16>> = None;
        while i < outer.len() {
            let start = i;
            let parent = self.parent_symbol_of_type_parameter(outer[i]);
            loop {
                i += 1;
                if !(i < outer.len() && self.parent_symbol_of_type_parameter(outer[i]) == parent) {
                    break;
                }
            }
            if outer[start..i] != arguments[start..i] {
                let slice = self.print_types(&arguments[start..i], builder, false);
                let reference = self.print_symbol(parent, builder, sf::TYPE, Some(slice)).text;
                prefix = Some(match prefix {
                    None => reference,
                    Some(prefix) => concat(&[&prefix, &utf16("."), &reference]),
                });
            }
        }
        let mut printed_arguments = None;
        if !arguments.is_empty() {
            let mut count = 0;
            if let Some(parameters) = self.object(target).type_parameters.clone() {
                count = parameters.len().min(arguments.len());
                // Defaulted arguments of the iterables are left out.
                let symbol = self.ty(t).symbol;
                let iterable = symbol != 0
                    && ["Iterable", "IterableIterator", "AsyncIterable", "AsyncIterableIterator"]
                        .iter()
                        .any(|name| self.is_global_type_symbol(symbol, name));
                if iterable {
                    while count > 0 {
                        let default = self.get_default_from_type_parameter(parameters[count - 1]);
                        if default == 0 || !self.is_type_identical_to(arguments[count - 1], default) {
                            break;
                        }
                        count -= 1;
                    }
                }
            }
            let slice = self.print_types(&arguments[i.min(count)..count], builder, false);
            if !slice.is_empty() {
                printed_arguments = Some(slice);
            }
        }
        arguments.clear();
        let symbol = self.ty(t).symbol;
        let reference = self.print_symbol(symbol, builder, sf::TYPE, printed_arguments);
        match prefix {
            None => reference,
            Some(prefix) => Printed::atom(concat(&[&prefix, &utf16("."), &reference.text])),
        }
    }

    fn is_global_type_symbol(&mut self, symbol: SymbolId, name: &str) -> bool {
        let atom = self.atom(name);
        let globals = self.globals;
        let found = self.table_get(globals, atom);
        found != 0 && self.get_merged_symbol(found) == symbol
    }

    fn parent_symbol_of_type_parameter(&mut self, t: TypeId) -> SymbolId {
        let symbol = self.ty(t).symbol;
        let declaration = self.symbol(symbol).declarations.first().copied();
        match declaration {
            Some(declaration) => {
                let parent = self.parent(declaration);
                self.node_symbol(parent)
            }
            None => 0,
        }
    }

    fn print_tuple(&mut self, t: TypeId, target: TypeId, mut arguments: Vec<TypeId>, builder: &mut Builder) -> Printed {
        let element_flags = self.tuple_element_flags(t);
        for i in 0..arguments.len().min(element_flags.len()) {
            arguments[i] = self.remove_missing_type(arguments[i], element_flags[i] & ef::OPTIONAL != 0);
        }
        let readonly = self.object(target).readonly;
        let arity = self.get_type_reference_arity(t).min(arguments.len());
        let mut elements = Vec::new();
        if arity > 0 {
            let printed = self.print_types(&arguments[..arity], builder, false);
            let labels = self.object(target).labeled_element_declarations.clone();
            for (i, node) in printed.into_iter().enumerate() {
                let flags_ = element_flags.get(i).copied().unwrap_or(ef::REQUIRED);
                let label = labels.as_ref().and_then(|l| l.get(i).copied()).filter(|l| l.is_some());
                elements.push(match label {
                    Some(declaration) => {
                        let name = self.tuple_element_label_text(declaration);
                        let dots = if flags_ & ef::VARIABLE != 0 { "..." } else { "" };
                        let question = if flags_ & ef::OPTIONAL != 0 { "?" } else { "" };
                        let type_text = if flags_ & ef::REST != 0 {
                            concat(&[&node.postfix_operand(), &utf16("[]")])
                        } else {
                            node.text
                        };
                        concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &type_text])
                    }
                    None if flags_ & ef::VARIABLE != 0 => {
                        let type_text = if flags_ & ef::REST != 0 {
                            concat(&[&node.postfix_operand(), &utf16("[]")])
                        } else {
                            node.text
                        };
                        concat(&[&utf16("..."), &type_text])
                    }
                    None if flags_ & ef::OPTIONAL != 0 => concat(&[&node.postfix_operand(), &utf16("?")]),
                    None => node.text,
                });
            }
        }
        let tuple = concat(&[&utf16("["), &join(elements, ", "), &utf16("]")]);
        if readonly {
            Printed::of(Shape::Operator, concat(&[&utf16("readonly "), &tuple]))
        } else {
            Printed::atom(tuple)
        }
    }

    fn tuple_element_label_text(&mut self, declaration: Node) -> Vec<u16> {
        let name = self.name(declaration);
        if matches!(self.kind(name), k::IDENTIFIER) {
            self.text_u16(name).to_vec()
        } else {
            self.unported("tuple labels from binding patterns")
        }
    }

    // Anonymous object types.

    fn print_anonymous_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let symbol = self.ty(t).symbol;
        if symbol == 0 {
            return self.print_object_type(t, builder);
        }
        if self.object_flags(t) & of::INSTANTIATION_EXPRESSION_TYPE != 0 {
            // The written `typeof` is kept when it stands for this very type. TypeScript overflows
            // its stack where the name cannot be reached; the type is written out instead.
            let node = self.object(t).node;
            if node.is_some() && self.kind(node) == k::TYPE_QUERY && !builder.reusing.contains(&t) {
                if self.get_type_from_type_node(node) == t {
                    builder.reusing.push(t);
                    let reused = self.try_reuse_type_node(node, builder);
                    builder.reusing.pop();
                    if let Some(printed) = reused {
                        return printed;
                    }
                }
            }
            if builder.visited.contains(&t) {
                return self.elided(builder);
            }
            return self.visit_and_transform(t, builder, |c, t, b| c.print_object_type(t, b));
        }
        let instance = self.is_class_instance_side(t);
        let meaning = if instance { sf::TYPE } else { sf::VALUE };
        let flags_ = self.symbol(symbol).flags;
        let written_out = builder.flags & WRITE_CLASS_AS_LITERAL != 0 && self.is_class_written_out(symbol, meaning, builder.enclosing);
        let as_name = flags_ & sf::CLASS != 0 && self.get_base_type_variable_of_class(symbol) == 0 && !written_out
            || flags_ & (sf::ENUM | sf::VALUE_MODULE) != 0
            || self.writes_type_of_function_symbol(t, symbol, builder);
        if as_name {
            return self.print_symbol(symbol, builder, meaning, None);
        }
        if builder.visited.contains(&t) {
            let alias = self.type_alias_of_type_literal(t);
            if alias != 0 {
                return self.print_symbol(alias, builder, sf::TYPE, None);
            }
            return self.elided(builder);
        }
        self.visit_and_transform(t, builder, |c, t, b| c.print_object_type(t, b))
    }

    fn is_class_instance_side(&mut self, t: TypeId) -> bool {
        let symbol = self.ty(t).symbol;
        symbol != 0
            && self.symbol(symbol).flags & sf::CLASS != 0
            && (t == self.get_declared_type_of_symbol(symbol)
                || self.flags(t) & tf::OBJECT != 0 && self.object_flags(t) & of::IS_CLASS_INSTANCE_CLONE != 0)
    }

    fn writes_type_of_function_symbol(&mut self, t: TypeId, symbol: SymbolId, builder: &Builder) -> bool {
        let flags_ = self.symbol(symbol).flags;
        let declarations = self.symbol(symbol).declarations.clone();
        let static_method = flags_ & sf::METHOD != 0 && declarations.iter().any(|&d| self.has_modifier(d, mf::STATIC));
        let non_local = flags_ & sf::FUNCTION != 0
            && (self.symbol(symbol).parent != 0
                || declarations.iter().any(|&d| matches!(self.kind(self.parent(d)), k::SOURCE_FILE | k::MODULE_BLOCK)));
        // Only a function that refers to itself is written by name, but in declarations.
        (static_method || non_local)
            && (builder.flags & USE_TYPE_OF_FUNCTION != 0 || builder.visited.contains(&t))
            && (builder.flags & USE_STRUCTURAL_FALLBACK == 0 || self.is_value_symbol_accessible(symbol, builder.enclosing, 0))
    }

    /// Whether a class cannot be named at `enclosing`, so that a declaration file writes the
    /// type of its instances out.
    fn is_hidden_class(&mut self, symbol: SymbolId, enclosing: Node) -> bool {
        symbol != 0
            && self.symbol(symbol).flags & sf::CLASS != 0
            && self.symbol(symbol).value_declaration.is_some()
            && self.symbol_accessibility(symbol, enclosing, sf::VALUE, false).is_hidden()
    }

    /// The same for the class itself: an expression has no name to write.
    fn is_class_written_out(&mut self, symbol: SymbolId, meaning: u32, enclosing: Node) -> bool {
        let declaration = self.symbol(symbol).value_declaration;
        declaration.is_some()
            && matches!(self.kind(declaration), k::CLASS_DECLARATION | k::CLASS_EXPRESSION)
            && (self.kind(declaration) != k::CLASS_DECLARATION
                || self.symbol_accessibility(symbol, enclosing, meaning, false).is_hidden())
    }

    fn type_alias_of_type_literal(&mut self, t: TypeId) -> SymbolId {
        let symbol = self.ty(t).symbol;
        if symbol == 0 || self.symbol(symbol).flags & sf::TYPE_LITERAL == 0 {
            return 0;
        }
        let Some(&declaration) = self.symbol(symbol).declarations.first() else {
            return 0;
        };
        let mut node = self.parent(declaration);
        while self.kind(node) == k::PARENTHESIZED_TYPE {
            node = self.parent(node);
        }
        if self.kind(node) == k::TYPE_ALIAS_DECLARATION {
            self.get_symbol_of_declaration(node)
        } else {
            0
        }
    }

    fn print_object_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        if self.is_generic_mapped_type(t) {
            return self.print_mapped_type(t, builder);
        }
        let resolved = self.resolve_structured_type_members(t);
        if resolved.properties.is_empty() && resolved.index_infos.is_empty() {
            if resolved.call_signatures.is_empty() && resolved.construct_signatures.is_empty() {
                builder.length += 2;
                return Printed::word("{}");
            }
            if resolved.call_signatures.len() == 1 && resolved.construct_signatures.is_empty() {
                return self.print_signature(resolved.call_signatures[0], SignatureShape::FunctionType, builder);
            }
            if resolved.construct_signatures.len() == 1 && resolved.call_signatures.is_empty() {
                return self.print_signature(resolved.construct_signatures[0], SignatureShape::ConstructorType, builder);
            }
        }
        // Abstract construct signatures are written as constructor types, intersected with the rest.
        let (abstract_signatures, others): (Vec<_>, Vec<_>) =
            resolved.construct_signatures.iter().copied().partition(|&s| self.signatures[s as usize].flags & 4 != 0);
        if !abstract_signatures.is_empty() {
            let mut types: Vec<TypeId> = abstract_signatures.iter().map(|&s| self.get_or_create_type_from_signature(s)).collect();
            let properties = resolved
                .properties
                .iter()
                .filter(|&&p| builder.flags & 2048 == 0 || self.symbol(p).flags & sf::PROTOTYPE == 0)
                .count();
            if resolved.call_signatures.len() + others.len() + resolved.index_infos.len() + properties != 0 {
                let symbol = self.ty(t).symbol;
                let rest = self.create_anonymous_type(
                    symbol,
                    resolved.members,
                    resolved.call_signatures.clone(),
                    others.into(),
                    resolved.index_infos.clone(),
                );
                types.push(rest);
            }
            let intersection = self.get_intersection_type(&types);
            return self.print_type(intersection, builder);
        }
        let saved = builder.flags;
        builder.flags |= 1 << 22;
        let members = self.print_members(t, builder);
        builder.flags = saved;
        builder.length += 2;
        if members.is_empty() {
            return Printed::word("{}");
        }
        Printed::atom(object_literal(members, builder.multiline))
    }

    fn print_members(&mut self, t: TypeId, builder: &mut Builder) -> Vec<Vec<u16>> {
        if self.truncation_reached(builder) {
            return vec![utf16("...;")];
        }
        let resolved = self.resolve_structured_type_members(t);
        let mut members = Vec::new();
        for &signature in resolved.call_signatures.iter() {
            let printed = self.print_signature(signature, SignatureShape::Call, builder);
            members.push(printed.text);
        }
        for &signature in resolved.construct_signatures.iter() {
            if self.signatures[signature as usize].flags & 4 != 0 {
                continue;
            }
            let printed = self.print_signature(signature, SignatureShape::Construct, builder);
            members.push(printed.text);
        }
        for &info in resolved.index_infos.iter() {
            let elided = self.object_flags(t) & of::REVERSE_MAPPED != 0;
            if !self.print_computed_name_members(info, builder, elided, &mut members) {
                members.push(self.print_index_signature(info, builder, elided));
            }
        }
        let properties = resolved.properties.clone();
        for (index, &property) in properties.iter().enumerate() {
            let i = index + 1;
            if builder.flags & WRITE_CLASS_AS_LITERAL != 0 {
                if self.symbol(property).flags & sf::PROTOTYPE != 0 {
                    continue;
                }
                // A class written out cannot keep a member to itself.
                if self.get_declaration_modifier_flags_from_symbol(property, false) & (mf::PRIVATE | mf::PROTECTED) != 0 {
                    let name = self.symbol_name(property);
                    self.cannot_be_declared(Problem::PrivateProperty(name));
                }
            }
            if self.truncation_reached(builder) && i + 2 < properties.len() - 1 {
                members.push(utf16(&format!("... {} more ...;", properties.len() - i)));
                self.print_property(properties[properties.len() - 1], builder, &mut members);
                break;
            }
            self.print_property(property, builder, &mut members);
        }
        members
    }

    /// `isDeclarationVisible`
    fn is_declaration_visible(&self, node: Node) -> bool {
        let parent = self.parent(node);
        match self.kind(node) {
            k::SOURCE_FILE | k::TYPE_PARAMETER | k::NAMESPACE_EXPORT_DECLARATION => true,
            k::BINDING_ELEMENT => self.is_declaration_visible(self.parent(parent)),
            k::VARIABLE_DECLARATION | k::MODULE_DECLARATION | k::CLASS_DECLARATION | k::INTERFACE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION | k::FUNCTION_DECLARATION | k::ENUM_DECLARATION | k::IMPORT_EQUALS_DECLARATION => {
                // `getDeclarationContainer`
                let mut container = node;
                while matches!(self.kind(container), k::VARIABLE_DECLARATION | k::VARIABLE_DECLARATION_LIST) {
                    container = self.parent(container);
                }
                let container = self.parent(container);
                let written = if self.kind(node) == k::VARIABLE_DECLARATION { self.parent(parent) } else { node };
                if !self.has_modifier(written, mf::EXPORT) {
                    return self.is_global_source_file(container);
                }
                self.is_declaration_visible(container)
            }
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE => !self.has_modifier(node, mf::PRIVATE | mf::PROTECTED) && self.is_declaration_visible(parent),
            k::CONSTRUCTOR | k::CONSTRUCT_SIGNATURE | k::CALL_SIGNATURE | k::INDEX_SIGNATURE | k::PARAMETER | k::MODULE_BLOCK
            | k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::TYPE_LITERAL | k::TYPE_REFERENCE | k::ARRAY_TYPE | k::TUPLE_TYPE
            | k::UNION_TYPE | k::INTERSECTION_TYPE | k::PARENTHESIZED_TYPE | k::NAMED_TUPLE_MEMBER => self.is_declaration_visible(parent),
            _ => false,
        }
    }

    /// `hasVisibleDeclarations`: also what an export could be added to.
    fn declaration_can_be_shown(&self, d: Node) -> bool {
        if self.kind(d) == k::IDENTIFIER || self.is_declaration_visible(d) {
            return true;
        }
        let statement = match self.kind(d) {
            k::IMPORT_CLAUSE => self.parent(d),
            k::NAMESPACE_IMPORT => self.parent(self.parent(d)),
            k::IMPORT_SPECIFIER => self.parent(self.parent(self.parent(d))),
            k::VARIABLE_DECLARATION => {
                let list = self.parent(d);
                let statement = self.parent(list);
                if self.kind(statement) != k::VARIABLE_STATEMENT {
                    return false;
                }
                statement
            }
            k::MODULE_DECLARATION | k::CLASS_DECLARATION | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION
            | k::FUNCTION_DECLARATION | k::ENUM_DECLARATION | k::IMPORT_EQUALS_DECLARATION => d,
            _ => return false,
        };
        !self.has_modifier(statement, mf::EXPORT) && self.is_declaration_visible(self.parent(statement))
    }

    /// An index signature written as the computed names that made it, when all can be named here.
    fn print_computed_name_members(&mut self, info: IndexInfoId, builder: &mut Builder, elided: bool, members: &mut Vec<Vec<u16>>) -> bool {
        let IndexInfo { is_readonly, components, .. } = self.index_infos[info as usize];
        if components == 0 || builder.enclosing.is_none() {
            return false;
        }
        let declarations = self.index_components[components as usize - 1].clone();
        for &declaration in declarations.iter() {
            let name = self.name(declaration);
            let expression = self.expression(name);
            if !u::is_entity_name_expression(self.tree(expression), expression.id) {
                return false;
            }
            // `isEntityNameVisible`: the name leads somewhere from here, to what can be seen.
            let mut first = expression;
            while self.kind(first) == k::PROPERTY_ACCESS_EXPRESSION {
                first = self.expression(first);
            }
            if self.kind(first) == k::IDENTIFIER {
                let found = self.resolve_entity_name(first, sf::VALUE | sf::EXPORT_VALUE, true, true, builder.enclosing);
                if found == 0 {
                    return false;
                }
                let hidden = !self.symbol(found).declarations.iter().all(|&d| self.declaration_can_be_shown(d));
                if hidden {
                    return false;
                }
            }
        }
        for declaration in declarations {
            if self.has_late_bindable_name(declaration) {
                continue;
            }
            let name = self.name(declaration);
            let expression = self.expression(name);
            let entity = self.entity_name_to_string(expression);
            let optional = matches!(
                self.kind(declaration),
                k::PROPERTY_SIGNATURE | k::PROPERTY_DECLARATION | k::METHOD_SIGNATURE | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR
            ) && self.child(declaration, F::QuestionToken).is_some();
            let value = if elided {
                self.elided(builder).text
            } else {
                let symbol = self.get_symbol_of_declaration(declaration);
                let t = self.get_type_of_symbol(symbol);
                self.print_type(t, builder).text
            };
            let readonly = if is_readonly { "readonly " } else { "" };
            let question = if optional { "?" } else { "" };
            builder.length += entity.len() + 2;
            members.push(concat(&[&utf16(readonly), &utf16("["), &entity, &utf16("]"), &utf16(question), &utf16(": "), &value, &utf16(";")]));
        }
        true
    }

    fn print_index_signature(&mut self, info: IndexInfoId, builder: &mut Builder, elided: bool) -> Vec<u16> {
        let IndexInfo { key_type, type_, is_readonly, declaration, .. } = self.index_infos[info as usize];
        let name = if declaration.is_some() {
            match self.elements(declaration, F::Parameters).first().copied() {
                Some(parameter) => {
                    let name = self.name(parameter);
                    self.declaration_name_to_string(name)
                }
                None => utf16("x"),
            }
        } else {
            utf16("x")
        };
        let key = self.print_type(key_type, builder).text;
        let value = if elided { self.elided(builder).text } else { self.print_type(type_, builder).text };
        builder.length += name.len() + 4;
        let readonly = if is_readonly { "readonly " } else { "" };
        concat(&[&utf16(readonly), &utf16("["), &name, &utf16(": "), &key, &utf16("]: "), &value, &utf16(";")])
    }

    /// A member of a declaration file's object type, with the documentation comments of the
    /// declaration it comes from (`preserveCommentsOn`).
    fn with_comments(&mut self, declaration: Node, member: Vec<u16>, builder: &Builder) -> Vec<u16> {
        // What a comment's `@property` says of a member is written above it.
        // A declaration file and a fix keep them; what is only shown does not.
        let fix = self.writing_fix || self.fix_comments;
        let kept = self.fix_comments || builder.flags & WRITE_CLASS_AS_LITERAL != 0;
        if kept && declaration.is_some() && self.kind(declaration) == k::JS_DOC_PROPERTY_TAG {
            if let Some(comment) = self.js_doc_comment_text(declaration).filter(|c| !c.is_empty()) {
                let mut out = utf16("/**\n * ");
                for unit in comment {
                    out.push(unit);
                    if unit == 10 {
                        out.extend(utf16(" * "));
                    }
                }
                out.extend(utf16("\n */\n"));
                out.extend(member);
                return out;
            }
        }
        if !kept
            || declaration.is_none()
            || builder.enclosing.is_none()
            || declaration.file != builder.enclosing.file
            || !fix && self.program.options.written.get("removeComments").is_some_and(|v| v == "true")
        {
            return member;
        }
        let text = &self.program.files[declaration.file as usize].text;
        let is = |i: usize, c: u8| text.get(i) == Some(&u16::from(c));
        // The columns of the blanks from the start of a line.
        let columns = |from: usize, to: usize| {
            text[from..to].iter().take_while(|&&c| c == 9 || c == 32).fold(0usize, |n, &c| n + if c == 9 { 4 - n % 4 } else { 1 })
        };
        let mut out = Vec::new();
        for range in leading_comment_ranges(text, self.pos(declaration) as usize) {
            let p = range.pos;
            // A declaration file takes documentation comments alone.
            if !fix && !(is(p, b'/') && is(p + 1, b'*') && (is(p + 2, b'*') && !is(p + 3, b'/') || is(p + 2, b'!'))) {
                continue;
            }
            let line_start = text[..p].iter().rposition(|&c| c == 10).map_or(0, |i| i + 1);
            let first = columns(line_start, text.len());
            // `emitNewLineBeforeLeadingCommentOfPosition`: a comment written on a later line
            // than the member starts on goes on one of its own.
            // (The isolated declarations fix writes its members one to a line already.)
            if !self.writing_fix && fix && out.is_empty() && text[self.pos(declaration) as usize..p].contains(&10) {
                out.push(10);
            }
            let noted = builder.mark && self.declaring == Some(declaration.file);
            if noted {
                out.extend(reuse::place_mark(p));
            }
            let text = &self.program.files[declaration.file as usize].text;
            let mut at = p;
            for (index, line) in text[p..range.end].split(|&c| c == 10).enumerate() {
                let blanks = line.iter().take_while(|&&c| c == 9 || c == 32).count();
                let end = line.iter().rposition(|&c| !matches!(c, 9 | 13 | 32)).map_or(blanks, |i| i + 1);
                if index > 0 {
                    out.push(10);
                    if blanks < end {
                        out.extend(std::iter::repeat_n(32u16, columns(at, at + line.len()).saturating_sub(first)));
                    }
                }
                out.extend_from_slice(&line[blanks.min(end)..end]);
                at += line.len() + 1;
            }
            if noted {
                out.extend(reuse::place_mark(range.end));
            }
            let text = &self.program.files[declaration.file as usize].text;
            let broken = text[range.end..].iter().find(|&&c| !matches!(c, 9 | 13 | 32)) == Some(&10);
            out.push(if broken { 10 } else { 32 });
        }
        out.extend(member);
        if fix {
            let end = self.end(declaration) as usize;
            let text = &self.program.files[declaration.file as usize].text;
            let trailing = super::isolated_fixes::comments_end(text, end);
            out.extend_from_slice(&text[end..trailing]);
            // A description also writes what follows the comma after the declaration.
            if !self.keep_source_lines
                && text.get(trailing) == Some(&u16::from(b','))
                && text.get(ferroedit_ts_syntax::chars::skip_trivia(text, trailing + 1)) != Some(&u16::from(b'}'))
            {
                let after = trailing + 1;
                let stop = super::isolated_fixes::comments_end(text, after);
                out.extend_from_slice(&text[after..stop]);
                // A comment that ends its line ends the line it is written on.
                if !self.writing_fix && stop > after && text[stop..].iter().find(|&&c| !matches!(c, 9 | 13 | 32)) == Some(&10) {
                    out.push(10);
                }
            }
        }
        out
    }

    fn print_property(&mut self, property: SymbolId, builder: &mut Builder, members: &mut Vec<Vec<u16>>) {
        let reverse_mapped = self.get_check_flags(property) & cf::REVERSE_MAPPED != 0;
        let placeholder = reverse_mapped && self.uses_placeholder(property, builder);
        let property_type =
            if placeholder { self.intrinsics.any } else { self.get_non_missing_type_of_symbol(property) };
        let name = self.print_property_name(property, builder.enclosing);
        let written = self.symbol(property);
        if self.tracked_symbols.is_some() && written.declarations.is_empty() && self.is_late_bound_name(written.name) {
            self.cannot_be_declared(Problem::NonSerializableProperty(name.clone()));
        }
        builder.length += self.symbol_name(property).len() + 1;
        let flags_ = self.symbol(property).flags;
        if flags_ & sf::ACCESSOR != 0 {
            let write_type = self.get_write_type_of_symbol(property);
            if !self.is_error_type(property_type) && !self.is_error_type(write_type) {
                let parent = self.symbol(property).parent;
                let property_declaration = self.get_declaration_of_kind(property, k::PROPERTY_DECLARATION);
                let in_class = parent != 0 && self.symbol(parent).flags & sf::CLASS != 0;
                if property_type != write_type || in_class && property_declaration.is_none() {
                    let mapper = self.links(property).mapper;
                    let getter = self.get_declaration_of_kind(property, k::GET_ACCESSOR);
                    if getter.is_some() {
                        let mut signature = self.get_signature_from_declaration(getter);
                        if mapper != 0 {
                            signature = self.instantiate_signature(signature, mapper, false);
                        }
                        let printed = self.print_signature(signature, SignatureShape::Get(name.clone()), builder);
                        members.push(printed.text);
                    }
                    let setter = self.get_declaration_of_kind(property, k::SET_ACCESSOR);
                    if setter.is_some() {
                        let mut signature = self.get_signature_from_declaration(setter);
                        if mapper != 0 {
                            signature = self.instantiate_signature(signature, mapper, false);
                        }
                        let printed = self.print_signature(signature, SignatureShape::Set(name.clone()), builder);
                        members.push(printed.text);
                    }
                    return;
                }
                if in_class && property_declaration.is_some() && self.has_modifier(property_declaration, mf::ACCESSOR) {
                    let type_text = self.print_type(property_type, builder).text;
                    members.push(concat(&[&utf16("get "), &name, &utf16("(): "), &type_text, &utf16(";")]));
                    let write_text = self.print_type(write_type, builder).text;
                    members.push(concat(&[&utf16("set "), &name, &utf16("(arg: "), &write_text, &utf16(");")]));
                    return;
                }
            }
        }
        let optional = if flags_ & sf::OPTIONAL != 0 { "?" } else { "" };
        if flags_ & (sf::FUNCTION | sf::METHOD) != 0
            && self.get_properties_of_object_type(property_type).is_empty()
            && !self.is_readonly_symbol(property)
        {
            let called = self.filter_type(property_type, |c, t| c.flags(t) & tf::UNDEFINED == 0);
            let signatures = self.get_signatures_of_type(called, false);
            for &signature in signatures.iter() {
                let printed = self.print_signature(signature, SignatureShape::Method(concat(&[&name, &utf16(optional)])), builder);
                let declaration = match self.signatures[signature as usize].declaration {
                    Node::NONE => self.symbol(property).value_declaration,
                    declaration => declaration,
                };
                let member = self.with_comments(declaration, printed.text, builder);
                members.push(member);
            }
            if !signatures.is_empty() || optional.is_empty() {
                return;
            }
        }
        // As written, when the annotation says what the property's type is. A mapped property
        // has only the declarations of the one it was made from.
        let mut declaration = self.symbol(property).value_declaration;
        if declaration.is_none() {
            let declarations = self.symbol(property).declarations.clone();
            declaration = declarations
                .iter()
                .copied()
                .find(|&d| self.get_effective_type_annotation_node(d).is_some())
                .or_else(|| declarations.first().copied())
                .unwrap_or(Node::NONE);
        }
        let written = if builder.enclosing.is_some()
            && declaration.is_some()
            && matches!(self.kind(declaration), k::PROPERTY_SIGNATURE | k::PROPERTY_DECLARATION | k::PARAMETER | k::VARIABLE_DECLARATION)
        {
            self.type_node(declaration)
        } else if builder.enclosing.is_some()
            && declaration.is_some()
            && matches!(self.kind(declaration), k::JS_DOC_PROPERTY_TAG | k::JS_DOC_PARAMETER_TAG)
        {
            self.get_effective_type_annotation_node(declaration)
        } else {
            Node::NONE
        };
        let reused = if written.is_some() && property_type != 0 {
            // `requiresAddingImplicitUndefined`: an optional property of a mapped type adds
            // `undefined` again to what already says it.
            let add = flags_ & (sf::PROPERTY | sf::OPTIONAL) == sf::PROPERTY | sf::OPTIONAL
                && self.links(property).mapped_type != 0
                && self.is_optional_declaration(declaration)
                && {
                    let t = self.get_type_of_symbol(property);
                    let first = if self.ty(t).flags & tf::UNION != 0 { self.types_of(t)[0] } else { t };
                    self.ty(first).flags & tf::UNDEFINED != 0 && first != self.intrinsics.missing
                };
            self.reuse_annotation(declaration, written, property_type, add, builder)
        } else if builder.enclosing.is_some() && declaration.is_some() && property_type != 0 {
            self.reuse_asserted_type(declaration, property_type, builder)
        } else {
            None
        };
        let type_text = match reused {
            _ if placeholder => self.elided(builder).text,
            Some(reused) => reused.text,
            None if property_type != 0 => {
                if reverse_mapped {
                    builder.reverse_mapped.push(property);
                }
                let text = self.print_type(property_type, builder).text;
                if reverse_mapped {
                    builder.reverse_mapped.pop();
                }
                text
            }
            None => utf16("any"),
        };
        let readonly = self.is_readonly_symbol(property);
        if readonly {
            builder.length += 9;
        }
        let readonly = if readonly { "readonly " } else { "" };
        let member = concat(&[&utf16(readonly), &name, &utf16(optional), &utf16(": "), &type_text, &utf16(";")]);
        let declared = self.symbol(property).value_declaration;
        let member = self.with_comments(declared, member, builder);
        members.push(member);
    }

    /// Whether a reverse mapped property is written as `...`, to end what would not end.
    fn uses_placeholder(&mut self, property: SymbolId, builder: &Builder) -> bool {
        const DEPTH: usize = 3;
        let stack = builder.reverse_mapped.clone();
        if stack.contains(&property) {
            return true;
        }
        if let Some(&last) = stack.last() {
            let t = self.links(last).property_type.unwrap_or(0);
            if self.object_flags(t) & of::ANONYMOUS == 0 {
                return true;
            }
        }
        if stack.len() < DEPTH {
            return false;
        }
        let own = self.links(property).mapped_type;
        let own = self.ty(own).symbol;
        stack[stack.len() - DEPTH..].iter().all(|&other| {
            let mapped = self.links(other).mapped_type;
            self.ty(mapped).symbol == own
        })
    }

    fn print_property_name(&mut self, property: SymbolId, outer: Node) -> Vec<u16> {
        let declarations = self.symbol(property).declarations.clone();
        if let Some(&first) = declarations.first() {
            let name = self.name_of_declaration(first);
            if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER {
                return self.text_u16(name).to_vec();
            }
        }
        let mut string_named = !declarations.is_empty();
        let mut single_quote = !declarations.is_empty();
        for &declaration in &declarations {
            let name = self.name_of_declaration(declaration);
            let is_string = name.is_some()
                && match self.kind(name) {
                    k::COMPUTED_PROPERTY_NAME => {
                        let expression = self.expression(name);
                        let t = self.check_expression_cached(expression, 0);
                        self.flags(t) & tf::STRING_LIKE != 0
                    }
                    kind => kind == k::STRING_LITERAL,
                };
            string_named = string_named && is_string;
            single_quote = single_quote
                && name.is_some()
                && self.kind(name) == k::STRING_LITERAL
                && self.text_of_node(name).first() == Some(&39);
        }
        let is_method = self.symbol(property).flags & sf::METHOD != 0;
        let quote = if single_quote { 39 } else { 34 };
        let literal_or_identifier = |raw: &[u16]| -> Vec<u16> {
            let method_named_new = is_method && raw == utf16("new").as_slice();
            if !method_named_new && is_identifier_text(raw, 99) {
                raw.to_vec()
            } else if !string_named && !method_named_new && is_numeric_literal_name(raw) && raw.first() != Some(&45) {
                number_to_string(ferroedit_ts_syntax::scanner::string_to_number(raw))
            } else {
                quoted(raw, quote)
            }
        };
        if let Some(name_type) = self.links(property).name_type {
            if self.flags(name_type) & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) != 0 {
                let atom = self.get_property_name_from_type(name_type);
                let value = self.atoms.get(atom).to_vec();
                if !is_identifier_text(&value, 99) && (string_named || !is_numeric_literal_name(&value)) {
                    return quoted(&value, quote);
                }
                if is_numeric_literal_name(&value) && value.first() == Some(&45) {
                    return concat(&[&utf16("["), &value, &utf16("]")]);
                }
                return literal_or_identifier(&value);
            }
            if self.flags(name_type) & tf::UNIQUE_ES_SYMBOL != 0 {
                let symbol = self.ty(name_type).symbol;
                // The name is written as it would be where the property is declared.
                let data = self.symbol(property);
                let enclosing = if data.value_declaration.is_some() {
                    data.value_declaration
                } else {
                    data.declarations.first().copied().unwrap_or(outer)
                };
                let expression = if enclosing.is_some() {
                    let chain = self.symbol_chain(symbol, enclosing, sf::VALUE);
                    let names: Vec<Vec<u16>> = chain.iter().map(|&s| self.symbol_name_as_written(s)).collect();
                    join(names, ".")
                } else {
                    self.symbol_name_as_written(symbol)
                };
                return concat(&[&utf16("["), &expression, &utf16("]")]);
            }
        }
        let raw = self.symbol_name(property);
        literal_or_identifier(&raw)
    }

    // Signatures.

    fn print_signature(&mut self, signature: SignatureId, shape: SignatureShape, builder: &mut Builder) -> Printed {
        // Types written inside an instantiated signature are read through its mapper.
        let outer = builder.mapper;
        let scope = builder.scope;
        // What a signature writes first is written first again after it.
        let written_parameters = builder.written_parameters.clone();
        let mapper = self.signatures[signature as usize].mapper;
        if mapper != 0 {
            builder.mapper = mapper;
        }
        let printed = self.print_signature_in_scope(signature, shape, builder);
        builder.mapper = outer;
        builder.scope = scope;
        builder.written_parameters = written_parameters;
        printed
    }

    fn print_signature_in_scope(&mut self, signature: SignatureId, shape: SignatureShape, builder: &mut Builder) -> Printed {
        let mut expanded = self.expanded_parameters(signature);
        if builder.scope == 0 && builder.enclosing.is_some() && self.signatures[signature as usize].declaration.is_some() && !expanded.is_empty() {
            self.signature_scopes += 1;
            builder.scope = self.signature_scopes;
        }
        // A spread before the end is written as the parameters are declared.
        let spread_early = expanded.len() > 1
            && expanded[..expanded.len() - 1].iter().any(|p| matches!(p, Parameter::Element { rest: true, .. }));
        if spread_early {
            expanded = self.signatures[signature as usize].parameters.iter().map(|&s| Parameter::Symbol(s)).collect();
        }
        builder.length += 3;
        // The flag stands for the signatures written inside this one too.
        let write_arguments = builder.signature_type_arguments;
        let (target, mapper) = (self.signatures[signature as usize].target, self.signatures[signature as usize].mapper);
        let target_parameters = if write_arguments && target != 0 && mapper != 0 {
            self.signatures[target as usize].type_parameters.clone().filter(|p| !p.is_empty())
        } else {
            None
        };
        let data_type_parameters = self.signatures[signature as usize].type_parameters.clone();
        let type_parameter_list: Vec<Vec<u16>> = match data_type_parameters {
            _ if target_parameters.is_some() => {
                let parameters = target_parameters.unwrap_or_else(super::data::empty_list);
                let mut printed = Vec::new();
                for &parameter in parameters.iter() {
                    let argument = self.instantiate_type(parameter, mapper);
                    printed.push(self.print_type(argument, builder).text);
                }
                printed
            }
            Some(parameters) if !parameters.is_empty() => parameters.iter().map(|&p| self.print_type_parameter(p, builder)).collect(),
            _ => Vec::new(),
        };
        let mut parameters: Vec<Vec<u16>> = expanded.into_iter().map(|p| self.print_parameter(p, builder)).collect();
        let this_parameter = self.signatures[signature as usize].this_parameter;
        if this_parameter != 0 {
            let printed = self.print_parameter(Parameter::Symbol(this_parameter), builder);
            parameters.insert(0, printed);
        }
        let parameter_list = parameters;
        let predicate = self.get_type_predicate_of_signature(signature);
        // A written predicate is kept too.
        let written_predicate = {
            let declaration = self.signatures[signature as usize].declaration;
            match (predicate.is_some(), self.written_return_type(declaration)) {
                (true, Some(written)) => {
                    let returned = self.get_return_type_of_signature(signature);
                    self.reuse_annotation(declaration, written, returned, false, builder)
                }
                _ => None,
            }
        };
        let result = match predicate {
            Some(_) if written_predicate.is_some() => written_predicate.map_or_else(Vec::new, |p| p.text),
            Some(predicate) => {
                let asserts = if matches!(predicate.kind, 2 | 3) { "asserts " } else { "" };
                let subject = if matches!(predicate.kind, 1 | 3) { self.atoms.get(predicate.parameter_name).to_vec() } else { utf16("this") };
                let mut text = concat(&[&utf16(asserts), &subject]);
                if let Some(t) = predicate.type_ {
                    text.extend(utf16(" is "));
                    text.extend(self.print_type(t, builder).text);
                }
                text
            }
            None => {
                let returned = self.get_return_type_of_signature(signature);
                let declaration = self.signatures[signature as usize].declaration;
                let written = self.written_return_type(declaration);
                let reused = match written {
                    Some(written) => self.reuse_annotation(declaration, written, returned, false, builder),
                    None => self.single_return_type(declaration, returned, builder),
                };
                match reused {
                    Some(reused) => reused.text,
                    // A predicate that was written and can't be copied is that of the
                    // declaration's own signature: a union of signatures may have none.
                    None => match written.filter(|&w| self.kind(w) == k::TYPE_PREDICATE) {
                        Some(_) => {
                            let own = self.get_signature_from_declaration(declaration);
                            match self.get_type_predicate_of_signature(own) {
                                Some(predicate) => {
                                    let asserts = if matches!(predicate.kind, 2 | 3) { "asserts " } else { "" };
                                    let subject = if matches!(predicate.kind, 1 | 3) { self.atoms.get(predicate.parameter_name).to_vec() } else { utf16("this") };
                                    let mut text = concat(&[&utf16(asserts), &subject]);
                                    if let Some(t) = predicate.type_ {
                                        text.extend(utf16(" is "));
                                        text.extend(self.print_type(t, builder).text);
                                    }
                                    text
                                }
                                None => self.print_type(returned, builder).text,
                            }
                        }
                        None => self.print_type(returned, builder).text,
                    },
                }
            }
        };
        if matches!(shape, SignatureShape::Parts) {
            builder.parts = Some(SignatureParts { type_parameters: type_parameter_list, parameters: parameter_list, result });
            return Printed::atom(Vec::new());
        }
        let type_parameters = if type_parameter_list.is_empty() {
            Vec::new()
        } else {
            concat(&[&utf16("<"), &join(type_parameter_list, ", "), &utf16(">")])
        };
        let parameters = concat(&[&utf16("("), &join(parameter_list, ", "), &utf16(")")]);
        let head = concat(&[&type_parameters, &parameters]);
        let colon = utf16(": ");
        let arrow = utf16(" => ");
        let semicolon = utf16(";");
        match shape {
            SignatureShape::Parts => unreachable!(),
            SignatureShape::FunctionType => Printed::of(Shape::Function, concat(&[&head, &arrow, &result])),
            SignatureShape::ConstructorType => {
                let abstract_ = if self.signatures[signature as usize].flags & 4 != 0 { "abstract " } else { "" };
                Printed::of(Shape::Function, concat(&[&utf16(abstract_), &utf16("new "), &head, &arrow, &result]))
            }
            SignatureShape::Call => Printed::atom(concat(&[&head, &colon, &result, &semicolon])),
            SignatureShape::Construct => Printed::atom(concat(&[&utf16("new "), &head, &colon, &result, &semicolon])),
            SignatureShape::Method(name) => Printed::atom(concat(&[&name, &head, &colon, &result, &semicolon])),
            SignatureShape::Get(name) => Printed::atom(concat(&[&utf16("get "), &name, &head, &colon, &result, &semicolon])),
            SignatureShape::Set(name) => Printed::atom(concat(&[&utf16("set "), &name, &head, &semicolon])),
        }
    }

    fn print_mapped_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        // `GenerateNamesForShadowedTypeParams` wraps some mapped types in a conditional type.
        if builder.flags & 4 != 0 {
            self.unported("printing mapped types with names for shadowed type parameters");
        }
        let declaration = self.object(t).declaration;
        let readonly = self.child(declaration, F::ReadonlyToken);
        let question = self.child(declaration, F::QuestionToken);
        let template = self.get_template_type_from_mapped_type(t);
        let parameter = self.get_type_parameter_from_mapped_type(t);
        let constraint = if self.is_mapped_type_with_keyof_constraint_declaration(t) {
            let modifiers_type = self.get_modifiers_type_from_mapped_type(t);
            let operand = self.print_type(modifiers_type, builder).operator_operand();
            concat(&[&utf16("keyof "), &operand])
        } else {
            let constraint = self.get_constraint_type_from_mapped_type(t);
            self.print_type(constraint, builder).text
        };
        let symbol = self.ty(parameter).symbol;
        let name = self.symbol_name_as_written(symbol);
        let name_type = self.get_name_type_from_mapped_type(t);
        let name_type = name_type.map(|n| self.print_type(n, builder).text);
        let optional = self.get_mapped_type_modifiers(t) & super::mapped::modifiers::INCLUDE_OPTIONAL != 0;
        let template = self.remove_missing_type(template, optional);
        let template = self.print_type(template, builder).text;
        builder.length += 10;
        let mut text = utf16("{ ");
        if readonly.is_some() {
            text.extend(utf16(match self.kind(readonly) {
                k::PLUS_TOKEN => "+readonly ",
                k::MINUS_TOKEN => "-readonly ",
                _ => "readonly ",
            }));
        }
        text.extend(utf16("["));
        text.extend(name);
        text.extend(utf16(" in "));
        text.extend(constraint);
        if let Some(name_type) = name_type {
            text.extend(utf16(" as "));
            text.extend(name_type);
        }
        text.extend(utf16("]"));
        if question.is_some() {
            text.extend(utf16(match self.kind(question) {
                k::PLUS_TOKEN => "+?",
                k::MINUS_TOKEN => "-?",
                _ => "?",
            }));
        }
        text.extend(utf16(": "));
        text.extend(template);
        text.extend(utf16("; }"));
        Printed::atom(text)
    }

    fn print_substitution_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let TypeData::Substitution { base_type, .. } = self.ty(t).data else {
            return Printed::word("?");
        };
        let base = self.print_type(base_type, builder);
        if !self.is_no_infer_type(t) {
            return base;
        }
        let symbol = self.get_global_symbol("NoInfer", sf::TYPE, false);
        if symbol == 0 {
            return base;
        }
        self.print_symbol(symbol, builder, sf::TYPE, Some(vec![base]))
    }

    fn print_infer_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let symbol = self.ty(t).symbol;
        let mut text = utf16("infer ");
        let name = self.symbol_name_as_written(symbol);
        builder.length += name.len() + 6;
        text.extend(name);
        if let Some(constraint) = self.get_constraint_of_type_parameter(t) {
            let inferred = self.get_inferred_type_parameter_constraint(t, true);
            if !(inferred != 0 && self.is_type_identical_to(constraint, inferred)) {
                builder.length += 9;
                text.extend(utf16(" extends "));
                text.extend(self.print_type(constraint, builder).text);
            }
        }
        Printed::of(Shape::Infer, text)
    }

    fn print_conditional_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let (check, extends) = self.conditional_check_and_extends(t);
        let check = self.print_type(check, builder);
        let needed = matches!(check.shape, Shape::Function | Shape::Conditional);
        let check = check.wrapped(needed);
        builder.length += 15;
        let parameters = self.conditional_root(t).infer_type_parameters.as_ref().map(|p| p.to_vec()).unwrap_or_default();
        let saved = std::mem::replace(&mut builder.infer_parameters, parameters);
        let extends = self.print_type(extends, builder);
        builder.infer_parameters = saved;
        let needed = extends.shape == Shape::Conditional;
        let extends = extends.wrapped(needed);
        let true_type = self.get_true_type_from_conditional_type(t);
        let true_type = self.print_branch(true_type, builder);
        let false_type = self.get_false_type_from_conditional_type(t);
        let false_type = self.print_branch(false_type, builder);
        Printed::of(
            Shape::Conditional,
            concat(&[&check, &utf16(" extends "), &extends, &utf16(" ? "), &true_type, &utf16(" : "), &false_type]),
        )
    }

    /// `typeToTypeNodeOrCircularityElision`.
    fn print_branch(&mut self, t: TypeId, builder: &mut Builder) -> Vec<u16> {
        if self.flags(t) & tf::UNION != 0 {
            if builder.visited.contains(&t) {
                return self.elided(builder).text;
            }
            return self.visit_and_transform(t, builder, |c, t, b| c.print_type(t, b)).text;
        }
        self.print_type(t, builder).text
    }

    fn print_type_parameter(&mut self, t: TypeId, builder: &mut Builder) -> Vec<u16> {
        let constraint = self.get_constraint_of_type_parameter(t);
        let constraint = constraint.map(|c| {
            // As written, when the written node still says the same.
            let written = match self.get_constraint_declaration(t) {
                Some(node) if self.get_type_from_type_node(node) == c => {
                    // A comment's braces are not written, though a declaration map has them.
                    if self.kind(node) == k::JS_DOC_TYPE_EXPRESSION {
                        // The type in them takes their place.
                        let inner = self.type_node(node);
                        let mark = std::mem::replace(&mut builder.mark, false);
                        let printed = self.try_reuse_type_node(inner, builder);
                        builder.mark = mark;
                        printed.map(|mut printed| {
                            printed.text = self.marked(node, std::mem::take(&mut printed.text), builder);
                            printed
                        })
                    } else {
                        self.try_reuse_type_node(node, builder)
                    }
                }
                _ => None,
            };
            written.unwrap_or_else(|| self.print_type(c, builder)).text
        });
        let modifiers = self.get_type_parameter_modifiers(t);
        let mut text = Vec::new();
        for (bit, word) in [(mf::CONST, "const "), (mf::IN, "in "), (mf::OUT, "out ")] {
            if modifiers & bit != 0 {
                text.extend(utf16(word));
            }
        }
        let symbol = self.ty(t).symbol;
        let name = self.symbol_name_as_written(symbol);
        // In a declaration file the name stands where the parameter was declared.
        let declared = self.symbol(symbol).declarations.first().copied().filter(|&d| self.kind(d) == k::TYPE_PARAMETER);
        let name = match declared {
            Some(declaration) => {
                let at = self.name(declaration);
                self.marked(at, name, builder)
            }
            None => name,
        };
        text.extend(name);
        if let Some(constraint) = constraint {
            text.extend(utf16(" extends "));
            text.extend(constraint);
        }
        let default = self.get_default_from_type_parameter(t);
        if default != 0 {
            text.extend(utf16(" = "));
            text.extend(self.print_type(default, builder).text);
        }
        text
    }

    /// The parameters of a signature, with a rest parameter of a tuple type spread out.
    fn expanded_parameters(&mut self, signature: SignatureId) -> Vec<Parameter> {
        self.expanded_parameter_lists(signature, true).swap_remove(0)
    }

    /// `getExpandedParameters`: one list, or one for each tuple of a union that a rest parameter
    /// takes.
    fn expanded_parameter_lists(&mut self, signature: SignatureId, first_only: bool) -> Vec<Vec<Parameter>> {
        let symbols: Vec<SymbolId> = self.signatures[signature as usize].parameters.to_vec();
        let mut parameters: Vec<Parameter> = symbols.iter().map(|&s| Parameter::Symbol(s)).collect();
        if self.signatures[signature as usize].flags & 1 == 0 {
            return vec![parameters];
        }
        let rest = *symbols.last().expect("a rest parameter");
        let rest_type = self.get_type_of_symbol(rest);
        if !self.is_tuple_type(rest_type) {
            if !first_only
                && self.flags(rest_type) & tf::UNION != 0
                && self.types_of(rest_type).iter().all(|&t| self.is_tuple_type(t))
            {
                let tuples = self.types_of(rest_type).to_vec();
                return tuples.into_iter().map(|t| self.expand_rest(signature, parameters.clone(), t)).collect();
            }
            return vec![parameters];
        }
        parameters = self.expand_rest(signature, parameters, rest_type);
        vec![parameters]
    }

    fn expand_rest(&mut self, signature: SignatureId, mut parameters: Vec<Parameter>, tuple: TypeId) -> Vec<Parameter> {
        parameters.pop();
        let rest_index = parameters.len();
        let elements = self.get_type_arguments(tuple).to_vec();
        let element_flags = self.tuple_element_flags(tuple);
        let mut names: Vec<Vec<u16>> = Vec::new();
        for i in 0..elements.len() {
            let atom = self.get_parameter_name_at_position_of(signature, rest_index + i, tuple);
            let mut name = self.atoms.get(atom).to_vec();
            let mut counter = 1;
            while names.contains(&name) {
                name = concat(&[self.atoms.get(atom), &utf16(&format!("_{counter}"))]);
                counter += 1;
            }
            names.push(name);
        }
        for (i, element) in elements.into_iter().enumerate() {
            let flags_ = element_flags.get(i).copied().unwrap_or(ef::REQUIRED);
            let t = if flags_ & ef::REST != 0 { self.create_array_type(element, false) } else { element };
            parameters.push(Parameter::Element {
                name: names[i].clone(),
                t,
                rest: flags_ & ef::VARIABLE != 0,
                optional: flags_ & ef::OPTIONAL != 0,
            });
        }
        parameters
    }

    fn written_return_type(&mut self, declaration: Node) -> Option<Node> {
        if declaration.is_none() || matches!(self.kind(declaration), k::CONSTRUCTOR) {
            return None;
        }
        let written = self.get_effective_return_type_node(declaration);
        written.is_some().then_some(written)
    }

    /// A declaration without a written type whose initializer asserts one
    /// (`typeFromPropertyAssignment`, `typeFromExpression`).
    fn reuse_asserted_type(&mut self, declaration: Node, t: TypeId, builder: &mut Builder) -> Option<Printed> {
        let kind = self.kind(declaration);
        if !matches!(kind, k::PROPERTY_ASSIGNMENT | k::PROPERTY_DECLARATION | k::VARIABLE_DECLARATION) {
            return None;
        }
        let mut expression = self.initializer(declaration);
        // A property assignment takes only the assertion itself.
        while kind != k::PROPERTY_ASSIGNMENT && expression.is_some() && self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
            expression = self.expression(expression);
        }
        if expression.is_none() || !matches!(self.kind(expression), k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) {
            return None;
        }
        let node = self.type_node(expression);
        if node.is_none() || self.is_const_type_reference(node) {
            return None;
        }
        if kind == k::PROPERTY_ASSIGNMENT {
            self.reuse_annotation(declaration, node, t, false, builder)
        } else {
            self.try_reuse_type_node(node, builder)
        }
    }

    /// The return type of a function without a written one, read off its one `return`
    /// (`typeFromSingleReturnExpression`). TypeScript writes this for the declaration of a
    /// signature even where the signature, one of a union, returns more.
    fn single_return_type(&mut self, declaration: Node, returned: TypeId, builder: &mut Builder) -> Option<Printed> {
        if declaration.is_none()
            || !matches!(
                self.kind(declaration),
                k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::METHOD_DECLARATION | k::GET_ACCESSOR
            )
            || self.function_flags(declaration) & 3 != 0
        {
            return None;
        }
        let body = self.body(declaration);
        if body.is_none() {
            return None;
        }
        let block = self.kind(body) == k::BLOCK;
        let mut expression = if block {
            match self.return_statements(body)[..] {
                [one] if self.parent(one) == body => self.expression(one),
                _ => return None,
            }
        } else {
            body
        };
        if expression.is_none() {
            return None;
        }
        let contextual = self.is_contextually_typed_return(expression);
        while self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
            expression = self.expression(expression);
        }
        let kind = self.kind(expression);
        if matches!(kind, k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) {
            let node = self.type_node(expression);
            if node.is_some() && !self.is_const_type_reference(node) {
                return (self.get_type_from_type_node(node) == returned).then(|| self.try_reuse_type_node(node, builder)).flatten();
            }
            return None;
        }
        if contextual {
            return None;
        }
        let keyword = match kind {
            k::NUMERIC_LITERAL => "number",
            k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_EXPRESSION => "string",
            k::BIG_INT_LITERAL => "bigint",
            k::TRUE_KEYWORD | k::FALSE_KEYWORD => "boolean",
            k::NULL_KEYWORD if self.strict_null_checks() => "null",
            k::NULL_KEYWORD => "any",
            k::IDENTIFIER if self.get_resolved_symbol(expression) == self.undefined_symbol => "undefined",
            k::PREFIX_UNARY_EXPRESSION => self.prefixed_literal(expression)?,
            // A literal of an arrow's own body is left to the signature, and so is an object
            // literal that can be written from its syntax (which TypeScript does not do yet).
            k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION | k::CLASS_EXPRESSION | k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION
                if (block || matches!(kind, k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION))
                    && (kind != k::OBJECT_LITERAL_EXPRESSION || self.needs_inferred_object_type(expression)) =>
            {
                let t = self.get_type_of_expression(expression);
                let t = self.get_regular_type_of_literal_type(t);
                let mut t = self.get_widened_type(t);
                if t == returned {
                    return None;
                }
                if builder.mapper != 0 {
                    t = self.instantiate_type(t, builder.mapper);
                }
                return Some(self.print_type(t, builder));
            }
            _ => return None,
        };
        builder.length += keyword.len() + 1;
        Some(Printed::atom(utf16(keyword)))
    }

    /// The opposite of `canGetTypeFromObjectLiteral`.
    fn needs_inferred_object_type(&mut self, literal: Node) -> bool {
        for property in self.elements(literal, F::Properties) {
            if matches!(self.kind(property), k::SHORTHAND_PROPERTY_ASSIGNMENT | k::SPREAD_ASSIGNMENT) {
                return true;
            }
            let name = self.name(property);
            if name.is_none() {
                continue;
            }
            match self.kind(name) {
                k::PRIVATE_IDENTIFIER => return true,
                k::COMPUTED_PROPERTY_NAME => {
                    let expression = self.expression(name);
                    let primitive = matches!(self.kind(expression), k::NUMERIC_LITERAL | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
                        || self.kind(expression) == k::PREFIX_UNARY_EXPRESSION && self.prefixed_literal(expression).is_some();
                    if !primitive {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn prefixed_literal(&mut self, node: Node) -> Option<&'static str> {
        if self.operator(node) != k::MINUS_TOKEN && self.operator(node) != k::PLUS_TOKEN {
            return None;
        }
        let operand = self.child(node, F::Operand);
        match self.kind(operand) {
            k::NUMERIC_LITERAL => Some("number"),
            k::BIG_INT_LITERAL if self.operator(node) == k::MINUS_TOKEN => Some("bigint"),
            _ => None,
        }
    }

    /// `isContextuallyTyped` of the one return expression.
    fn is_contextually_typed_return(&mut self, expression: Node) -> bool {
        let mut node = self.parent(expression);
        while node.is_some() {
            match self.kind(node) {
                k::CALL_EXPRESSION | k::JSX_ELEMENT | k::JSX_EXPRESSION => return true,
                _ => {
                    if !self.is_function_like_declaration(node) && self.get_effective_type_annotation_node(node).is_some() {
                        return true;
                    }
                }
            }
            node = self.parent(node);
        }
        false
    }

    fn print_parameter(&mut self, parameter: Parameter, builder: &mut Builder) -> Vec<u16> {
        let symbol = match parameter {
            Parameter::Element { name, t, rest, optional } => {
                // The type is written first, then the name is counted.
                let type_text = self.print_type(t, builder).text;
                builder.length += name.len() + 3;
                let dots = if rest { "..." } else { "" };
                let question = if optional { "?" } else { "" };
                return concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &type_text]);
            }
            Parameter::Symbol(symbol) => symbol,
        };
        let declaration = self
            .symbol(symbol)
            .declarations
            .iter()
            .copied()
            .find(|&d| self.kind(d) == k::PARAMETER)
            // `getEffectiveParameterDeclaration`: a comment's `@param` stands for one.
            .or_else(|| {
                if self.get_check_flags(symbol) != 0 || self.symbol(symbol).flags & sf::TRANSIENT != 0 {
                    return None;
                }
                self.symbol(symbol).declarations.iter().copied().find(|&d| self.kind(d) == k::JS_DOC_PARAMETER_TAG)
            });
        let mut t = self.get_type_of_symbol(symbol);
        if let Some(declaration) = declaration {
            if self.requires_adding_implicit_undefined(declaration) {
                t = self.get_optional_type(t, false);
            }
        }
        let reused = match declaration {
            Some(declaration) => {
                let written = self.get_effective_type_annotation_node(declaration);
                if written.is_some() {
                    let add = self.requires_adding_implicit_undefined(declaration);
                    self.reuse_annotation(declaration, written, t, add, builder)
                } else {
                    None
                }
            }
            None => None,
        };
        let type_text = reused.unwrap_or_else(|| self.print_type(t, builder)).text;
        let check = self.get_check_flags(symbol);
        let rest = declaration.is_some_and(|d| {
            // `isRestParameter`: `...` as a token or in a JSDoc type.
            let written = if self.kind(d) == k::JS_DOC_PARAMETER_TAG { self.tag_type_node(d) } else { self.type_node(d) };
            self.child(d, F::DotDotDotToken).is_some() || written.is_some() && self.kind(written) == k::JS_DOC_VARIADIC_TYPE
        }) || check & cf::REST_PARAMETER != 0;
        let optional = declaration.is_some_and(|d| self.is_optional_parameter(d)) || check & cf::OPTIONAL_PARAMETER != 0;
        let name = match declaration {
            Some(declaration) => {
                let name = self.name(declaration);
                if name.is_none() {
                    self.symbol_name(symbol)
                } else {
                    self.print_binding_name(name)
                }
            }
            None => self.symbol_name(symbol),
        };
        builder.length += self.symbol_name(symbol).len() + 3;
        let dots = if rest { "..." } else { "" };
        let question = if optional { "?" } else { "" };
        concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &type_text])
    }

    /// A parameter's name or binding pattern, without its initializers.
    fn print_binding_name(&mut self, name: Node) -> Vec<u16> {
        match self.kind(name) {
            k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => {
                let object = self.kind(name) == k::OBJECT_BINDING_PATTERN;
                let mut elements = Vec::new();
                for element in self.elements(name, F::Elements) {
                    if self.kind(element) == k::OMITTED_EXPRESSION {
                        elements.push(Vec::new());
                        continue;
                    }
                    let mut text = Vec::new();
                    if self.child(element, F::DotDotDotToken).is_some() {
                        text.extend(utf16("..."));
                    }
                    let property = self.child(element, F::PropertyName);
                    if property.is_some() {
                        text.extend(self.text_of_node(property));
                        text.extend(utf16(": "));
                    }
                    let inner = self.name(element);
                    text.extend(self.print_binding_name(inner));
                    elements.push(text);
                }
                if elements.is_empty() {
                    return utf16(if object { "{}" } else { "[]" });
                }
                let trailing = self.list_info(name, F::Elements).is_some_and(|(_, _, comma)| comma);
                let mut inner = join(elements, ", ");
                if trailing || self.elements(name, F::Elements).last().is_some_and(|&e| self.kind(e) == k::OMITTED_EXPRESSION) {
                    inner.push(u16::from(b','));
                }
                if object {
                    concat(&[&utf16("{ "), &inner, &utf16(" }")])
                } else {
                    concat(&[&utf16("["), &inner, &utf16("]")])
                }
            }
            k::QUALIFIED_NAME => {
                let right = self.child(name, F::Right);
                self.text_u16(right).to_vec()
            }
            _ => self.text_of_node(name),
        }
    }

    pub(crate) fn requires_adding_implicit_undefined(&mut self, parameter: Node) -> bool {
        if !self.strict_null_checks() {
            return false;
        }
        let initializer = self.initializer(parameter).is_some();
        let property = self.has_modifier(parameter, mf::PARAMETER_PROPERTY_MODIFIER);
        let optional = self.is_optional_parameter(parameter);
        let required_initialized = !optional && initializer && !property;
        let optional_property = optional && !initializer && property;
        if !(required_initialized || optional_property) {
            return false;
        }
        let type_node = self.get_effective_type_annotation_node(parameter);
        if type_node.is_none() {
            return true;
        }
        let t = self.get_type_from_type_node(type_node);
        !(self.is_error_type(t) || self.contains_undefined_type(t))
    }

    pub(crate) fn is_optional_parameter(&mut self, node: Node) -> bool {
        if self.has_effective_question_token(node) {
            return true;
        }
        if self.kind(node) != k::PARAMETER {
            return false;
        }
        let function = self.parent(node);
        if self.initializer(node).is_some() {
            let signature = self.get_signature_from_declaration(function);
            let index = self.elements(function, F::Parameters).iter().position(|&p| p == node).unwrap_or(0);
            return index >= self.get_min_argument_count(signature, 3);
        }
        // A parameter of an immediately called function past its arguments.
        let mut current = function;
        let mut parent = self.parent(current);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            current = parent;
            parent = self.parent(current);
        }
        if matches!(self.kind(function), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
            && self.kind(parent) == k::CALL_EXPRESSION
            && self.expression(parent) == current
        {
            let arguments = self.elements(parent, F::Arguments).len();
            let index = self.elements(function, F::Parameters).iter().position(|&p| p == node).unwrap_or(0);
            return self.type_node(node).is_none() && self.child(node, F::DotDotDotToken).is_none() && index >= arguments;
        }
        false
    }

    // Names.

    /// `getNameOfSymbolAsWritten`.
    pub(crate) fn symbol_name_as_written(&mut self, symbol: SymbolId) -> Vec<u16> {
        let symbol = self.remapped_references.get(&symbol).copied().unwrap_or(symbol);
        let declarations = self.symbol(symbol).declarations.clone();
        if let Some(&first) = declarations.first() {
            let named = declarations.iter().copied().find(|&d| self.name_of_declaration(d).is_some());
            if let Some(declaration) = named {
                // A property made by `Object.defineProperty` is written by its name, unquoted.
                if self.kind(declaration) == k::CALL_EXPRESSION {
                    return self.symbol_name(symbol);
                }
                let name = self.name_of_declaration(declaration);
                if self.kind(name) == k::COMPUTED_PROPERTY_NAME && self.get_check_flags(symbol) & cf::LATE == 0 {
                    if let Some(name_type) = self.links(symbol).name_type {
                        if self.flags(name_type) & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) != 0 {
                            return self.print_property_name(symbol, Node::NONE);
                        }
                    }
                }
                return self.declaration_name_to_string(name);
            }
            let parent = self.parent(first);
            if parent.is_some() && self.kind(parent) == k::VARIABLE_DECLARATION {
                let name = self.name(parent);
                return self.declaration_name_to_string(name);
            }
            match self.kind(first) {
                k::CLASS_EXPRESSION => return utf16("(Anonymous class)"),
                k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => return utf16("(Anonymous function)"),
                _ => {}
            }
        }
        self.symbol_name(symbol)
    }

    /// The symbol behind the module's name, written as an import type writes it.
    pub(crate) fn module_specifier_of(&mut self, symbol: SymbolId) -> Option<Vec<u16>> {
        if self.symbol(symbol).flags & sf::MODULE == 0 {
            return None;
        }
        let name = self.atoms.get(self.symbol(symbol).name).to_vec();
        let file = self.get_declaration_of_kind(symbol, k::SOURCE_FILE);
        let quoted_name = name.len() > 1 && name.first() == Some(&34) && name.last() == Some(&34);
        if file.is_some() && !self.is_external_or_common_js_module(file.file) {
            return None;
        }
        // A declaration file names a module as an import in its file would.
        if let (true, Some(from), true) = (self.tracked_symbols.is_some(), self.declaring, file.is_some()) {
            if let Some(specifier) = self.declared_specifier(from, symbol, file.file) {
                if String::from_utf16_lossy(&specifier).contains("/node_modules/") {
                    self.cannot_be_declared(Problem::UnsafeImport(specifier.clone()));
                }
                return Some(specifier);
            }
        }
        // Without a file to write it from, TypeScript takes the quoted name of the module.
        if quoted_name {
            return Some(name[1..name.len() - 1].to_vec());
        }
        file.is_some().then(|| utf16(&self.program.files[file.file as usize].file_name))
    }

    /// The name an import gives a symbol (`getNameForExportedSymbol`).
    pub(crate) fn exported_name(&mut self, symbol: SymbolId) -> Vec<u16> {
        let name = self.symbol(symbol).name;
        if name != self.names.export_equals && self.atoms.get(name) != utf16("default").as_slice() {
            return self.symbol_name_as_written(symbol);
        }
        for declaration in self.symbol(symbol).declarations.clone() {
            let written = match self.kind(declaration) {
                k::EXPORT_ASSIGNMENT => {
                    let value = self.expression(declaration);
                    let skipped = ferroedit_ts_syntax::utilities::skip_outer_expressions(self.tree(value), value.id, ferroedit_ts_syntax::utilities::outer::ALL);
                    self.at(value, skipped)
                }
                k::EXPORT_SPECIFIER if self.symbol(symbol).flags == sf::ALIAS => self.child(declaration, F::PropertyName),
                _ => self.name(declaration),
            };
            if written.is_some() && self.kind(written) == k::IDENTIFIER {
                return self.text_u16(written).to_vec();
            }
        }
        let parent = self.symbol(symbol).parent;
        let parent_name = self.atoms.get(self.symbol(parent).name).to_vec();
        if parent_name.first() != Some(&34) {
            return parent_name;
        }
        super::es_module::module_identifier(&parent_name[1..parent_name.len().saturating_sub(1)])
    }

    /// The name of a symbol with the namespaces and modules around it.
    fn qualified_name(&mut self, symbol: SymbolId) -> Vec<u16> {
        let parent = self.get_parent_of_symbol(symbol);
        let name = self.symbol_name_as_written(symbol);
        // An unresolved name is written back as the source qualified it.
        if parent != 0 && self.get_check_flags(symbol) & cf::UNRESOLVED != 0 {
            let outer = self.qualified_name(parent);
            return concat(&[&outer, &utf16("."), &name]);
        }
        if parent == 0 || parent == symbol || self.symbol(parent).flags & (sf::TYPE_LITERAL | sf::OBJECT_LITERAL) != 0 {
            return name;
        }
        if let Some(specifier) = self.module_specifier_of(parent) {
            return concat(&[&utf16("import("), &quoted(&specifier, 34), &utf16(")."), &name]);
        }
        if self.symbol(parent).flags & (sf::MODULE | sf::ENUM) == 0 {
            return name;
        }
        let outer = self.qualified_name(parent);
        concat(&[&outer, &utf16("."), &name])
    }

    fn entity_name_with_arguments(&mut self, symbol: SymbolId, arguments: Vec<Printed>) -> Vec<u16> {
        let mut name = self.qualified_name(symbol);
        if !arguments.is_empty() {
            name.push(u16::from(b'<'));
            name.extend(join(arguments.into_iter().map(|a| a.text).collect(), ", "));
            name.push(u16::from(b'>'));
        }
        name
    }

    fn print_symbol(&mut self, symbol: SymbolId, builder: &mut Builder, meaning: u32, arguments: Option<Vec<Printed>>) -> Printed {
        let query = meaning == sf::VALUE;
        // The names the symbol is written with here; a module at their head is written as an import.
        let modules = builder.flags & tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE == 0;
        let chain = if builder.enclosing.is_some() { self.type_symbol_chain(symbol, builder.enclosing, meaning, modules) } else { vec![symbol] };
        if let Some(specifier) = self.module_specifier_of(chain[0]) {
            builder.length += specifier.len() + 10;
            let written = arguments.map(|a| join(a.into_iter().map(|a| a.text).collect(), ", ")).filter(|a| !a.is_empty());
            let close = |mut text: Vec<u16>| {
                if let Some(written) = &written {
                    text.push(u16::from(b'<'));
                    text.extend_from_slice(written);
                    text.push(u16::from(b'>'));
                }
                text
            };
            // Where the name can be imported, it is written by itself.
            if self.auto_imports.is_some() && chain.len() > 1 {
                if let Some(collected) = &mut self.auto_imports {
                    collected.push(chain[1]);
                }
                let mut name = self.exported_name(chain[1]);
                for &part in &chain[2..] {
                    name.push(u16::from(b'.'));
                    name.extend(self.symbol_name_as_written(part));
                }
                return Printed::atom(close(name));
            }
            let mut import = concat(&[&utf16("import("), &quoted(&specifier, 34)]);
            // Under Node's rules a module of the other format is imported with its mode written.
            if matches!(self.program.options.emit_module_resolution_kind(), 3 | 99) {
                let target = self.get_declaration_of_kind(chain[0], k::SOURCE_FILE);
                if target.is_some() && self.program.files[target.file as usize].implied_format == 99 {
                    let context = builder.enclosing.is_some().then(|| self.program.files[builder.enclosing.file as usize].implied_format);
                    if context != Some(99) {
                        import.extend(utf16(", { with: { \"resolution-mode\": \"import\" } }"));
                    }
                }
            }
            import.push(u16::from(b')'));
            for &part in &chain[1..] {
                import.push(u16::from(b'.'));
                // A default export goes by `default` from another file.
                if self.atoms.get(self.symbol(part).name) == utf16("default").as_slice() {
                    import.extend(utf16("default"));
                } else {
                    import.extend(self.symbol_name_as_written(part));
                }
            }
            let import = close(import);
            return if query {
                Printed::of(Shape::Query, concat(&[&utf16("typeof "), &import]))
            } else {
                Printed::atom(import)
            };
        }
        let mut name = if builder.flags & flags::USE_FULLY_QUALIFIED_TYPE != 0 && self.symbol(symbol).flags & sf::TYPE_PARAMETER == 0 {
            self.qualified_name(symbol)
        } else {
            self.symbol_name_as_written(symbol)
        };
        if builder.enclosing.is_some() {
            if chain.len() > 1 {
                let mut names: Vec<Vec<u16>> = chain.iter().map(|&s| self.symbol_name_as_written(s)).collect();
                // A default export reached through a module, or written where no alias may
                // stand for it, goes by `default`.
                for (i, &s) in chain.iter().enumerate().skip(1) {
                    let through_alias = self.symbol(chain[i - 1]).flags & sf::ALIAS != 0;
                    if self.atoms.get(self.symbol(s).name) == utf16("default").as_slice()
                        && (!through_alias || builder.flags & tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE == 0)
                    {
                        names[i] = utf16("default");
                    }
                }
                // A signature writes the type parameters of a generic container too
                // (`lookupTypeParameterNodes`).
                if builder.flags & crate::generated::flags::node_builder_flags::WRITE_TYPE_PARAMETERS_IN_QUALIFIED_NAME != 0 {
                    let enclosing = builder.enclosing;
                    for i in 0..chain.len() - 1 {
                        if !builder.written_parameters.insert(chain[i]) {
                            continue;
                        }
                        let (arguments, _) = self.container_type_arguments(chain[i], chain[i + 1], enclosing, builder.length);
                        names[i].extend(arguments);
                    }
                }
                name = join(names, ".");
            } else if chain[0] != symbol {
                name = self.symbol_name_as_written(chain[0]);
            }
        }
        // TypeScript counts the first name of the chain twice.
        let first = name.iter().position(|&c| c == u16::from(b'.')).unwrap_or(name.len());
        builder.length += name.len() + 1 + first + 1;
        let mut named = None;
        match arguments {
            Some(arguments) if !arguments.is_empty() => {
                name.push(u16::from(b'<'));
                name.extend(join(arguments.into_iter().map(|a| a.text).collect(), ", "));
                name.push(u16::from(b'>'));
            }
            _ => named = Some((symbol, 0)),
        }
        if query {
            Printed::of(Shape::Query, concat(&[&utf16("typeof "), &name]))
        } else {
            Printed { shape: Shape::Atom, text: name, named }
        }
    }
}

enum SignatureShape {
    /// The parts apart, for a declaration to be made of them.
    Parts,
    FunctionType,
    ConstructorType,
    Call,
    Construct,
    Method(Vec<u16>),
    Get(Vec<u16>),
    Set(Vec<u16>),
}

#[derive(Clone)]
enum Parameter {
    Symbol(SymbolId),
    Element { name: Vec<u16>, t: TypeId, rest: bool, optional: bool },
}

/// A parameter as written for signature help.
pub(crate) struct ShownParameter {
    pub label: Vec<u16>,
    /// The parameter, or zero for an element of a tuple.
    pub symbol: SymbolId,
    pub rest: bool,
}
