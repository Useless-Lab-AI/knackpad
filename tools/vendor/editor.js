import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { highlightSelectionMatches, openSearchPanel, search, searchKeymap } from "@codemirror/search";
import { EditorState, Transaction } from "@codemirror/state";
import {
  EditorView,
  crosshairCursor,
  drawSelection,
  highlightActiveLine,
  keymap,
  lineNumbers,
  rectangularSelection,
} from "@codemirror/view";

// A plain-text editor with one item per line: multiple cursors, Alt-drag
// rectangular selection, undo history and a find/replace panel. The user
// cannot add or remove lines, since every line stands for one item.
// `phrases` are the texts of the find panel, by their English ones.
export function create(parent, text, phrases, onChange) {
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc: text,
      extensions: [
        lineNumbers(),
        history(),
        drawSelection(),
        EditorState.allowMultipleSelections.of(true),
        rectangularSelection(),
        crosshairCursor(),
        highlightActiveLine(),
        highlightSelectionMatches(),
        search({ top: true }),
        EditorState.phrases.of(phrases),
        EditorState.transactionFilter.of((transaction) =>
          transaction.docChanged &&
          transaction.annotation(Transaction.userEvent) &&
          transaction.newDoc.lines !== transaction.startState.doc.lines
            ? []
            : transaction,
        ),
        keymap.of([...defaultKeymap, ...historyKeymap, ...searchKeymap]),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) onChange(update.state.doc.toString());
        }),
      ],
    }),
  });
  return {
    getText: () => view.state.doc.toString(),
    setText: (value) =>
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: value } }),
    openSearch: () => openSearchPanel(view),
    focus: () => view.focus(),
  };
}
