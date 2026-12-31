//! What the compiler keeps beside a node while it emits (`node.emitNode`), and its flags.

use ferroedit_ts_syntax::ast::NodeId;
use ferroedit_ts_syntax::hash::HashMap;

/// The position of a node that was made rather than parsed (TypeScript's -1).
pub const SYNTHESIZED: u32 = u32::MAX;

/// `EmitFlags`
pub mod emit {
    pub const SINGLE_LINE: u32 = 1;
    pub const MULTI_LINE: u32 = 2;
    pub const NO_SUBSTITUTION: u32 = 8;
    pub const NO_LEADING_SOURCE_MAP: u32 = 32;
    pub const NO_TRAILING_SOURCE_MAP: u32 = 64;
    pub const NO_NESTED_SOURCE_MAPS: u32 = 128;
    pub const NO_TOKEN_LEADING_SOURCE_MAPS: u32 = 256;
    pub const NO_TOKEN_TRAILING_SOURCE_MAPS: u32 = 512;
    pub const NO_LEADING_COMMENTS: u32 = 1024;
    pub const NO_TRAILING_COMMENTS: u32 = 2048;
    pub const NO_COMMENTS: u32 = 3072;
    pub const NO_NESTED_COMMENTS: u32 = 4096;
    pub const HELPER_NAME: u32 = 8192;
    pub const EXPORT_NAME: u32 = 16384;
    pub const LOCAL_NAME: u32 = 32768;
    pub const INTERNAL_NAME: u32 = 65536;
    pub const INDENTED: u32 = 131072;
    pub const NO_INDENTATION: u32 = 262144;
    pub const ASYNC_FUNCTION_BODY: u32 = 524288;
    pub const REUSE_TEMP_VARIABLE_SCOPE: u32 = 1048576;
    pub const CUSTOM_PROLOGUE: u32 = 2097152;
    pub const NO_HOISTING: u32 = 4194304;
    pub const ITERATOR: u32 = 8388608;
    pub const NO_ASCII_ESCAPING: u32 = 16777216;
    /// `this` in the function is written as the `_this` that stands for it.
    pub const CAPTURES_THIS: u32 = 16;
}

/// `ListFormat`
pub mod list {
    pub const MULTI_LINE: u32 = 1;
    pub const PRESERVE_LINES: u32 = 2;
    pub const LINES_MASK: u32 = 3;
    pub const BAR_DELIMITED: u32 = 4;
    pub const AMPERSAND_DELIMITED: u32 = 8;
    pub const COMMA_DELIMITED: u32 = 16;
    pub const ASTERISK_DELIMITED: u32 = 32;
    pub const DELIMITERS_MASK: u32 = 60;
    pub const ALLOW_TRAILING_COMMA: u32 = 64;
    pub const INDENTED: u32 = 128;
    pub const SPACE_BETWEEN_BRACES: u32 = 256;
    pub const SPACE_BETWEEN_SIBLINGS: u32 = 512;
    pub const BRACES: u32 = 1024;
    pub const PARENTHESIS: u32 = 2048;
    pub const ANGLE_BRACKETS: u32 = 4096;
    pub const SQUARE_BRACKETS: u32 = 8192;
    pub const BRACKETS_MASK: u32 = 15360;
    pub const OPTIONAL_IF_UNDEFINED: u32 = 16384;
    pub const OPTIONAL_IF_EMPTY: u32 = 32768;
    pub const PREFER_NEW_LINE: u32 = 65536;
    pub const NO_TRAILING_NEW_LINE: u32 = 131072;
    pub const NO_INTERVENING_COMMENTS: u32 = 262144;
    pub const NO_SPACE_IF_EMPTY: u32 = 524288;
    pub const SPACE_AFTER_LIST: u32 = 2097152;

    pub const MODIFIERS: u32 = 2359808;
    pub const HERITAGE_CLAUSES: u32 = 512;
    pub const SINGLE_LINE_TYPE_LITERAL_MEMBERS: u32 = 768;
    pub const MULTI_LINE_TYPE_LITERAL_MEMBERS: u32 = 32897;
    pub const SINGLE_LINE_TUPLE_TYPE_ELEMENTS: u32 = 528;
    pub const MULTI_LINE_TUPLE_TYPE_ELEMENTS: u32 = 657;
    pub const UNION_TYPE_CONSTITUENTS: u32 = 516;
    pub const INTERSECTION_TYPE_CONSTITUENTS: u32 = 520;
    pub const OBJECT_BINDING_PATTERN_ELEMENTS: u32 = 525136;
    pub const ARRAY_BINDING_PATTERN_ELEMENTS: u32 = 524880;
    pub const OBJECT_LITERAL_PROPERTIES: u32 = 526226;
    pub const ARRAY_LITERAL_ELEMENTS: u32 = 8914;
    pub const COMMA_LIST_ELEMENTS: u32 = 528;
    pub const CALL_ARGUMENTS: u32 = 2576;
    pub const NEW_ARGUMENTS: u32 = 18960;
    pub const TEMPLATE_SPANS: u32 = 262144;
    pub const SINGLE_LINE_BLOCK_STATEMENTS: u32 = 768;
    pub const MULTI_LINE_BLOCK_STATEMENTS: u32 = 129;
    pub const VARIABLE_DECLARATIONS: u32 = 528;
    pub const SINGLE_LINE_FUNCTION_BODY: u32 = 768;
    pub const MULTI_LINE_FUNCTION_BODY: u32 = 1;
    pub const CLASS_MEMBERS: u32 = 129;
    pub const INTERFACE_MEMBERS: u32 = 129;
    pub const ENUM_MEMBERS: u32 = 145;
    pub const CASE_BLOCK_CLAUSES: u32 = 129;
    pub const NAMED_IMPORTS_OR_EXPORTS: u32 = 525136;
    pub const JSX_CHILDREN: u32 = 262144;
    pub const JSX_ATTRIBUTES: u32 = 262656;
    pub const CASE_CLAUSE_STATEMENTS: u32 = 163969;
    pub const HERITAGE_CLAUSE_TYPES: u32 = 528;
    pub const SOURCE_FILE_STATEMENTS: u32 = 131073;
    pub const DECORATORS: u32 = 2146305;
    pub const TYPE_ARGUMENTS: u32 = 53776;
    pub const TYPE_PARAMETERS: u32 = 53776;
    pub const PARAMETERS: u32 = 2576;
    pub const INDEX_SIGNATURE_PARAMETERS: u32 = 8848;
}

/// `node.emitNode`, with what TypeScript keeps on the node itself for made nodes.
#[derive(Clone, Debug, Default)]
pub struct EmitNode {
    pub flags: u32,
    /// The node this one was made from, or 0.
    pub original: NodeId,
    /// The range whose comments are written around the node, where it is not the node's own.
    pub comment_range: Option<(u32, u32)>,
    /// The range the source map gives the node, where it is not the node's own.
    pub source_map_range: Option<(u32, u32)>,
    pub starts_on_new_line: Option<bool>,
    /// A made string literal written with single quotes.
    pub single_quote: bool,
    /// Block comments written before the node (`addSyntheticLeadingComment`).
    pub leading_comments: Vec<Vec<u16>>,
    /// Block comments written after the node (`addSyntheticTrailingComment`).
    pub trailing_comments: Vec<Vec<u16>>,
    /// The range of the type annotation that stood after the node (`setTypeNode`).
    pub type_range: Option<(u32, u32)>,
    /// The name a class takes where it is written, or that its `__setFunctionName` block sets.
    pub assigned_name: NodeId,
    /// The `_classThis` of a class, or that its `_classThis = this` block assigns.
    pub class_this: NodeId,
    /// A class whose private `static` members are written another way whatever the target
    /// (`TransformPrivateStaticElements`).
    pub private_statics: bool,
    /// The range the source map gives the closing brace of a block that was not written.
    pub close_brace_range: Option<(u32, u32)>,
    /// A call of the function a class is wrapped in (`InternalEmitFlags.TypeScriptClassWrapper`).
    pub class_wrapper: bool,
}

pub type EmitNodes = HashMap<NodeId, EmitNode>;

/// What the printer writes in place of a node, where the node is written as an expression.
pub type Substitutions = HashMap<NodeId, NodeId>;
