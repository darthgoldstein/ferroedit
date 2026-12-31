//! The printer of TypeScript 5.9.3 (`createPrinter`), as `getEmitOutput` of Monaco 0.58.0's
//! TypeScript worker runs it. `tests/conformance/ts-emit-run.cjs` compares it with the pinned
//! compiler.

pub mod factory;
pub mod node;
pub mod paren;
pub mod printer;
pub mod source_map;
pub mod text;
pub mod transform;
pub mod writer;

pub use node::{EmitNode, EmitNodes};
pub use printer::{print_bundle, print_file, reference_lines, BundleFile, Printer, PrinterOptions};

/// Starts a source position noted in the text of a type written for a declaration file: two
/// units of the private use area follow it, the position's high and low twelve bits.
pub const PLACE_MARK: u16 = 0xFDD0;
