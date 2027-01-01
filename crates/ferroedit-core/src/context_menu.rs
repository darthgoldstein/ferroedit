//! The editor's context menu: which entries it has. The navigation
//! entries appear only with their provider, the peek ones in a submenu
//! (`goToCommands.js`).

/// What the editor can do where the menu opens.
#[derive(Debug, Default, Clone, Copy)]
pub struct Abilities {
    pub definition: bool,
    pub declaration: bool,
    pub type_definition: bool,
    pub implementation: bool,
    pub references: bool,
    pub symbols: bool,
    pub read_only: bool,
    pub rename: bool,
    pub format_document: bool,
    /// Range formatting, with a non-empty selection.
    pub format_selection: bool,
    pub code_actions: bool,
}

/// One entry: a command, or the head of a submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: &'static str,
    /// The command it runs; `None` for a submenu.
    pub command: Option<&'static str>,
    pub keybinding: Option<&'static str>,
    pub submenu: Vec<Item>,
}

fn item(label: &'static str, command: &'static str) -> Item {
    Item { label, command: Some(command), keybinding: None, submenu: Vec::new() }
}

fn keyed(label: &'static str, command: &'static str, mac: &'static str, other: &'static str, is_mac: bool) -> Item {
    Item { keybinding: Some(if is_mac { mac } else { other }), ..item(label, command) }
}

pub fn context_menu(can: Abilities, is_mac: bool) -> Vec<Item> {
    let mut items = Vec::new();
    if can.definition {
        items.push(keyed("Go to Definition", "editor.action.revealDefinition", "⌘F12", "Ctrl+F12", is_mac));
    }
    if can.declaration {
        items.push(item("Go to Declaration", "editor.action.revealDeclaration"));
    }
    if can.type_definition {
        items.push(item("Go to Type Definition", "editor.action.goToTypeDefinition"));
    }
    if can.implementation {
        items.push(keyed("Go to Implementations", "editor.action.goToImplementation", "⌘F12", "Ctrl+F12", is_mac));
    }
    if can.references {
        items.push(keyed("Go to References", "editor.action.goToReferences", "Shift+F12", "Shift+F12", is_mac));
    }
    if can.symbols {
        items.push(keyed("Go to Symbol...", "editor.action.quickOutline", "⌘⇧O", "Ctrl+Shift+O", is_mac));
    }
    let peek: Vec<Item> = [
        (can.definition, "Peek Definition", "editor.action.peekDefinition"),
        (can.declaration, "Peek Declaration", "editor.action.peekDeclaration"),
        (can.type_definition, "Peek Type Definition", "editor.action.peekTypeDefinition"),
        (can.implementation, "Peek Implementations", "editor.action.peekImplementation"),
        (can.references, "Peek References", "editor.action.referenceSearch.trigger"),
    ]
    .into_iter()
    .filter_map(|(offered, label, command)| offered.then(|| item(label, command)))
    .collect();
    if !peek.is_empty() {
        items.push(Item { label: "Peek", command: None, keybinding: None, submenu: peek });
    }
    let writable = !can.read_only;
    if writable && can.rename {
        items.push(item("Rename Symbol", "editor.action.rename"));
    }
    if writable {
        items.push(item("Change All Occurrences", "editor.action.changeAll"));
    }
    if can.format_document {
        items.push(item("Format Document", "editor.action.formatDocument"));
    }
    if can.format_selection {
        items.push(item("Format Selection", "editor.action.formatSelection"));
    }
    if writable && can.code_actions {
        items.push(item("Refactor...", "editor.action.refactor"));
        items.push(item("Source Action...", "editor.action.sourceAction"));
    }
    items.push(item("Cut", "cut"));
    items.push(item("Copy", "copy"));
    items.push(item("Paste", "paste"));
    items.push(item("Command Palette", "editor.action.quickCommand"));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| item.label).collect()
    }

    #[test]
    fn entries_follow_abilities() {
        let none = context_menu(Abilities { read_only: true, ..Default::default() }, false);
        assert_eq!(labels(&none), ["Cut", "Copy", "Paste", "Command Palette"]);
        let all = context_menu(
            Abilities { definition: true, rename: true, code_actions: true, ..Default::default() },
            true,
        );
        assert_eq!(
            labels(&all),
            ["Go to Definition", "Peek", "Rename Symbol", "Change All Occurrences",
             "Refactor...", "Source Action...", "Cut", "Copy", "Paste", "Command Palette"],
        );
        assert_eq!(all[0].keybinding, Some("⌘F12"));
        assert_eq!(labels(&all[1].submenu), ["Peek Definition"]);
    }
}
