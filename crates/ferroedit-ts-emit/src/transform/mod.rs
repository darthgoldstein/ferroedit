//! The transforms of `getScriptTransformers`, in the compiler's order. So far: the type
//! syntax (`transformTypeScript`) and ECMAScript modules (`transformECMAScriptModule`).

mod commonjs;
mod declarations;
mod decorators;
mod es2015;
mod downlevel;
mod entities;
mod es_decorators;
mod esm;
mod flatten;
mod generators;
mod helpers;
mod jsx;
mod metadata;
mod rewrite;
mod typescript;
mod using;

pub use declarations::{Problem, Reported, DeclarationOptions, DeclarationResolver, Literal, Visibility, Written};
use ferroedit_ts_syntax::ast::{NodeId, Tree};
use ferroedit_ts_syntax::hash::{HashMap, HashSet};

use crate::factory::Factory;
use crate::node::{EmitNodes, Substitutions};

/// An enum member's or `const` enum access's value.
#[derive(Clone, Debug)]
pub enum Constant {
    Number(f64),
    String(Vec<u16>),
}

/// What the transforms ask the checker (`EmitResolver`). Nodes are those of the parsed tree.
pub trait Resolver {
    fn is_referenced_alias_declaration(&mut self, node: NodeId) -> bool;
    fn is_value_alias_declaration(&mut self, node: NodeId) -> bool;
    fn is_top_level_value_import_equals(&mut self, node: NodeId) -> bool;
    /// The value, and whether the initializer is a string by its syntax.
    fn enum_member_value(&mut self, member: NodeId) -> (Option<Constant>, bool);
    /// `getTypeReferenceSerializationKind` of the name of a type, seen from a class.
    fn type_serialization_kind(&mut self, type_name: NodeId, class: NodeId) -> u32;
    /// The value of an access to a `const` enum member.
    fn constant_value(&mut self, access: NodeId) -> Option<Constant>;
    /// The namespace or enum whose export a name refers to from within it, or 0.
    fn referenced_export_container(&mut self, name: NodeId) -> NodeId;
    /// Whether nothing within `container` declares `name` again.
    /// The factory that makes the element opened here, as the parts of its name.
    fn jsx_factory(&mut self, location: NodeId) -> Vec<Vec<u16>>;
    fn jsx_fragment_factory(&mut self) -> Option<Vec<Vec<u16>>>;
    /// The import clause or specifier that the name, used at `location`, stands for; 0 for none.
    fn referenced_import(&mut self, location: NodeId, name: &[u16]) -> NodeId;
    /// The declaration of the local value that the name stands for; 0 for none.
    fn referenced_value_declaration(&mut self, name: NodeId) -> NodeId;
    /// The names inside a decorated class that refer to the class itself.
    fn class_references(&mut self, class: NodeId) -> Vec<(NodeId, NodeId)>;
    fn is_unique_local_name(&mut self, name: &[u16], container: NodeId) -> bool;
    /// The name the file that `specifier` resolves to is asked for by, where it is not by
    /// what is written: its `amd-module` name, or its place in the one file written.
    fn external_module_name(&mut self, _specifier: NodeId) -> Option<Vec<u16>> {
        None
    }
    /// Whether the checker marked the node with one of `NodeCheckFlags`.
    fn has_node_check_flag(&mut self, _node: NodeId, _flag: u32) -> bool {
        false
    }
    /// Whether the block-scoped name declared here is renamed where it becomes a `var`.
    fn is_declaration_with_colliding_name(&mut self, _declaration: NodeId) -> bool {
        false
    }
    /// The renamed declaration that a name refers to; 0 for none.
    fn declaration_with_colliding_name(&mut self, _name: NodeId) -> NodeId {
        0
    }
    fn is_binding_captured_by_node(&mut self, _node: NodeId, _declaration: NodeId) -> bool {
        false
    }
    fn is_arguments_local_binding(&mut self, _name: NodeId) -> bool {
        false
    }
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub target: u32,
    pub module: u32,
    /// Whether `module` was set, rather than computed from the target.
    pub module_set: bool,
    /// The `module` option as it stands for the program. `module` is the format of this file,
    /// which differs from it for the Node formats and for `.mts` and `.cts` files.
    pub module_option: u32,
    pub jsx: u32,
    /// The module of the automatic runtime, where the file is made with it.
    pub jsx_import: Option<Vec<u16>>,
    /// The name `React` is reached by.
    pub react_namespace: Vec<u16>,
    pub file_name: Vec<u16>,
    /// Whether the file is a CommonJS module by what it assigns.
    pub common_js: bool,
    pub experimental_decorators: bool,
    pub emit_decorator_metadata: bool,
    pub strict_null_checks: bool,
    pub es_module_interop: bool,
    pub import_helpers: bool,
    pub use_define_for_class_fields: bool,
    pub rewrite_import_extensions: bool,
    pub downlevel_iteration: bool,
    /// Whether the program is written as one file (`outFile`).
    pub bundle: bool,
    /// The name of this file's module in that one.
    pub bundle_name: Option<Vec<u16>>,
    /// The names generated for the files written before this one in it.
    pub generated: HashSet<Vec<u16>>,
    pub always_strict: bool,
    pub preserve_const_enums: bool,
    pub isolated_modules: bool,
    pub verbatim_module_syntax: bool,
    pub remove_comments: bool,
}

/// A transformed file: its tree, what the emitter keeps beside it, and the names to replace.
pub struct Transformed {
    pub tree: Tree,
    pub nodes: EmitNodes,
    pub substitutions: Substitutions,
    /// The helper functions the file calls, in the order they are written in.
    pub helpers: Vec<&'static str>,
    /// The helpers that function bodies define ahead of their statements.
    pub block_helpers: HashMap<NodeId, String>,
    /// Whether the file holds something that is not ported: its output is then not to be used.
    pub unsupported: bool,
    /// The names that no file written after this one may generate.
    pub generated: HashSet<Vec<u16>>,
}

pub fn transform(tree: &Tree, text: &[u16], resolver: &mut dyn Resolver, options: &Options) -> Transformed {
    let mut factory = Factory::new(tree.clone());
    factory.generated = options.generated.clone();
    let mut substitutions = Substitutions::default();
    typescript::transform(&mut factory, &mut substitutions, text, resolver, options);
    decorators::transform(&mut factory, &mut substitutions, resolver, options);
    jsx::transform(&mut factory, text, resolver, options);
    let disposed = using::transform(&mut factory, options);
    let decorated = es_decorators::transform(&mut factory, options);
    let lowered = downlevel::transform(&mut factory, resolver, options);
    let written = (options.target < 2 && lowered).then(|| es2015::transform(&mut factory, resolver, options, text));
    let catches = if written.is_some() { generators::transform(&mut factory) } else { Default::default() };
    rewrite::transform(&mut factory, options, tree.external_module_indicator != 0);
    esm::transform(&mut factory, &mut substitutions, tree, options);
    let complete = commonjs::transform(&mut factory, &mut substitutions, tree, resolver, options) && lowered && disposed && decorated;
    let complete = complete && written.as_ref().is_none_or(|w| !w.unsupported);
    if let Some(written) = written {
        es2015::substitute(&mut factory, resolver, written, catches);
    }
    factory.name_temporaries();
    factory.helpers.sort_by_key(|h| (h.0, h.1));
    let mut helpers: Vec<&'static str> = if factory.external_helpers { Vec::new() } else { factory.helpers.iter().map(|h| h.2).collect() };
    if factory.module_body != 0 && !helpers.is_empty() {
        factory.block_helpers.insert(factory.module_body, helpers.join("\n"));
        helpers.clear();
    }
    Transformed { tree: factory.tree, nodes: factory.nodes, substitutions, helpers, block_helpers: factory.block_helpers, unsupported: !complete, generated: factory.generated }
}

/// The declaration file of a TypeScript file, as a tree to print.
pub struct Declared {
    pub tree: Tree,
    pub nodes: EmitNodes,
    /// Every name in the file could be written.
    pub complete: bool,
    /// Whether the file holds something that is not ported.
    pub unsupported: bool,
    /// What it could not say, in the order met.
    pub diagnostics: Vec<Reported>,
}

pub fn declarations(
    tree: &Tree,
    text: &[u16],
    resolver: &mut dyn DeclarationResolver,
    options: &DeclarationOptions,
) -> Declared {
    let mut factory = Factory::new(tree.clone());
    let (complete, ported, diagnostics) = declarations::transform(&mut factory, resolver, text, crate::printer::line_starts(text), options);
    factory.name_temporaries();
    Declared { tree: factory.tree, nodes: factory.nodes, complete, unsupported: !ported, diagnostics }
}
