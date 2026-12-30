//! TypeScript's `addMissingResolutionModeImportAttribute` quick fix.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::Checker;

impl<'p> Checker<'p> {
    pub(crate) fn fix_resolution_mode(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let from = if token.written { token.node } else { self.token_parent(token) };
        let node = self.find_ancestor(from, |c, n| matches!(c.kind(n), k::IMPORT_DECLARATION | k::IMPORT_TYPE));
        if !node.is_some() {
            return;
        }
        let quote = self.file_quote(fixes.file);
        let quoted = |text: &str| [vec![quote], units(text), vec![quote]].concat();
        // "import", unless that would change the file the module's name stands for.
        let specifier = if self.kind(node) == k::IMPORT_DECLARATION {
            self.child(node, F::ModuleSpecifier)
        } else {
            self.child(self.child(node, F::Argument), F::Literal)
        };
        let mode = if specifier.is_some() && self.program.files[node.file as usize].require_only.contains(&String::from_utf16_lossy(&self.atoms.get(self.text(specifier)))) {
            "require"
        } else {
            "import"
        };
        let attribute = [quoted("resolution-mode"), units(": "), quoted(mode)].concat();
        let file = node.file;
        let text = fixes.text;
        let from = self.fix_start(node) as usize;
        let attributes = self.child(node, F::Attributes);
        let mut tracker = Tracker::default();
        let new = if attributes.is_some() {
            // Into the braces there are.
            let elements = self.elements(attributes, F::Elements);
            let Some(&last) = elements.last() else { return };
            let at = self.end(last) as usize;
            [text[from..at].to_vec(), units(", "), attribute, text[at..self.end(node) as usize].to_vec()].concat()
        } else if self.kind(node) == k::IMPORT_DECLARATION {
            let at = self.end(self.child(node, F::ModuleSpecifier)) as usize;
            [text[from..at].to_vec(), units(" with { "), attribute, units(" };")].concat()
        } else {
            let at = self.end(self.child(node, F::Argument)) as usize;
            [text[from..at].to_vec(), units(", { with: { "), attribute, units(" } }"), text[at..self.end(node) as usize].to_vec()].concat()
        };
        debug_assert_eq!(file, fixes.file);
        self.replace(&mut tracker, node, new);
        self.fix_if_changed(fixes, tracker, "addMissingResolutionModeImportAttribute", description(d::Add_resolution_mode_import_attribute, &[]), out);
    }
}
