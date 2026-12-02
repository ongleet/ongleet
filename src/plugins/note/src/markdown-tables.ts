import { StateEffect, StateField, type EditorState, type Range } from '@codemirror/state';
import { syntaxTree } from '@codemirror/language';
import { Decoration, EditorView, WidgetType, type DecorationSet } from '@codemirror/view';

const focused = StateEffect.define<boolean>();
const hasFocus = StateField.define({
  create: () => false,
  update: (value, transaction) => {
    for (const effect of transaction.effects) if (effect.is(focused)) value = effect.value;
    return value;
  },
});

class TablePreview extends WidgetType {
  constructor(
    readonly source: string,
    readonly from: number,
  ) {
    super();
  }

  eq(other: TablePreview) {
    return this.source === other.source && this.from === other.from;
  }

  toDOM(view: EditorView) {
    const wrapper = document.createElement('div');
    wrapper.className = 'note-table-preview';
    const table = wrapper.appendChild(document.createElement('table'));
    const lines = this.source.split('\n');
    const rows: { from: number; to: number; cells: { from: number; text: string }[] }[] = [];
    syntaxTree(view.state).iterate({
      from: this.from,
      to: this.from + this.source.length,
      enter: (node) => {
        if (node.name === 'TableHeader' || node.name === 'TableRow')
          rows.push({ from: node.from, to: node.to, cells: [] });
        if (node.name === 'TableCell') {
          const row = rows.at(-1);
          if (row && node.from >= row.from && node.to <= row.to)
            row.cells.push({ from: node.from, text: view.state.sliceDoc(node.from, node.to) });
        }
      },
    });
    const alignment =
      lines[1]
        ?.replace(/^\s*\|/, '')
        .replace(/\|\s*$/, '')
        .split('|') ?? [];
    const head = table.appendChild(document.createElement('thead'));
    const body = table.appendChild(document.createElement('tbody'));
    rows.forEach((row, index) => {
      const tr = (index === 0 ? head : body).appendChild(document.createElement('tr'));
      row.cells.forEach((cell, column) => {
        const td = tr.appendChild(document.createElement(index === 0 ? 'th' : 'td'));
        td.textContent = cell.text.replace(/\\\|/g, '|');
        const separator = alignment[column]?.trim() ?? '';
        td.style.textAlign = separator.endsWith(':')
          ? separator.startsWith(':')
            ? 'center'
            : 'right'
          : 'left';
        td.addEventListener('mousedown', (event) => {
          if (event.button !== 0) return;
          event.preventDefault();
          view.dispatch({
            selection: { anchor: cell.from },
            effects: focused.of(true),
            scrollIntoView: true,
          });
          view.focus();
        });
      });
    });
    return wrapper;
  }

  ignoreEvent() {
    return true;
  }
}

function previews(state: EditorState): DecorationSet {
  const ranges: Range<Decoration>[] = [];
  syntaxTree(state).iterate({
    enter: (node) => {
      if (node.name !== 'Table') return;
      // Nested tables retain their source so list and quote prefixes stay editable.
      if (node.node.parent?.name !== 'Document') return false;
      const editing =
        state.field(hasFocus) &&
        state.selection.ranges.some((range) => range.from <= node.to && range.to >= node.from);
      if (!editing)
        ranges.push(
          Decoration.replace({
            widget: new TablePreview(state.sliceDoc(node.from, node.to), node.from),
            block: true,
          }).range(node.from, node.to),
        );
      return false;
    },
  });
  return Decoration.set(ranges, true);
}

const tables = StateField.define<DecorationSet>({
  create: previews,
  update: (_value, transaction) => previews(transaction.state),
  provide: (field) => EditorView.decorations.from(field),
});

export const markdownTables = [
  hasFocus,
  tables,
  EditorView.domEventHandlers({
    focus: (_event, view) => {
      view.dispatch({ effects: focused.of(true) });
    },
    blur: (_event, view) => {
      view.dispatch({ effects: focused.of(false) });
    },
  }),
];
