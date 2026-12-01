import { t } from '../../../../i18n';
import type { Thread } from '../comments';
import type { DiscussionIndex } from '../discussion-index';
import { useEffect, useMemo, useSyncExternalStore, type RefObject } from 'react';
import { Button, Disclosure, DisclosureTrigger } from '../../../../components/Controls';
import { FileIcon } from '../../../../components/FileIcon';
import { FolderIcon } from '../../../../components/FolderIcon';
import { buildFileTree, type FileTreeNode } from '../file-tree';
import type { FileChange } from '../git';
import type { DiffSelection } from '../selection-state';
import { useDiffRenderDiagnostic } from '../render-diagnostics';

/** Render directory groups with selection updates isolated from comparison state. */
export function FileTree({
  files,
  selection,
  tree,
  viewer,
  visible,
  onSelect,
  labels,
  discussions,
  onComment,
}: {
  files: FileChange[];
  selection: DiffSelection;
  tree: RefObject<HTMLElement | null>;
  viewer: RefObject<HTMLDivElement | null>;
  visible: boolean;
  onSelect: (file: FileChange) => void;
  labels: Record<string, string>;
  discussions: DiscussionIndex;
  onComment: (thread: Thread, commentId: string, file?: FileChange) => void;
}) {
  const selected = useSyncExternalStore(selection.subscribe, selection.getSnapshot);
  useDiffRenderDiagnostic('FileTree', { files, selected, visible });
  useEffect(() => {
    const container = tree.current;
    if (!visible || !container) return;
    const source = viewer.current;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let frame = 0;
    const reveal = () => {
      const row = container.querySelector<HTMLElement>('button[aria-current="true"]');
      if (!row) return;
      for (
        let parent = row.parentElement;
        parent && parent !== container;
        parent = parent.parentElement
      ) {
        if (parent instanceof HTMLDetailsElement && !parent.open) parent.open = true;
      }
      // Read geometry before the single write. Fractional pixels must not cause
      // repeated reveals when a row is already within the viewport.
      const bounds = container.getBoundingClientRect();
      const item = row.getBoundingClientRect();
      const top = bounds.top + container.clientTop;
      const bottom = top + container.clientHeight;
      const offset = container.scrollTop;
      const delta =
        item.top < top - 1 ? item.top - top : item.bottom > bottom + 1 ? item.bottom - bottom : 0;
      if (!delta) return;
      const next = Math.max(
        0,
        Math.min(container.scrollHeight - container.clientHeight, offset + delta),
      );
      if (Math.abs(next - offset) > 1) container.scrollTo({ top: next, behavior: 'instant' });
    };
    const settled = () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(reveal);
    };
    const schedule = () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      timer = setTimeout(settled, 180);
    };
    // Highlight immediately, but postpone tree scrolling until the viewer settles.
    source?.addEventListener('scroll', schedule, { passive: true });
    schedule();
    return () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      source?.removeEventListener('scroll', schedule);
    };
  }, [selected, files, visible, tree, viewer]);
  const root = useMemo(() => buildFileTree(files), [files]);

  const renderThreads = (threads: readonly Thread[], file?: FileChange) => (
    <ul className="diff-tree-comments">
      {threads.map((thread) => {
        const comment = thread.comments[0];
        if (!comment) return null;
        const location = thread.orphan ? thread.original : thread.location;
        const label = location.side
          ? t('{side} line {line}', {
              side: location.side === 'old' ? t('Old') : t('New'),
              line: location.line!,
            })
          : t('File discussion');
        const count = `${thread.comments.length} ${thread.comments.length === 1 ? t('message') : t('messages')}`;
        return (
          <li key={thread.id}>
            <Button
              title={`${location.path} · ${label} · ${count} · ${comment.origin}: ${comment.text}`}
              onClick={() => onComment(thread, comment.id, file)}
            >
              <span className="diff-comment-bubble" aria-hidden="true" />
              <span className="file-tree-label">{comment.text.replace(/\s+/g, ' ')}</span>
              <small title={count} aria-label={count}>
                {thread.comments.length}
              </small>
              {location.line && (
                <small>
                  {location.side === 'old' ? '−' : '+'}
                  {location.line}
                </small>
              )}
            </Button>
          </li>
        );
      })}
    </ul>
  );

  const render = (node: FileTreeNode) => (
    <ul>
      {[...node.directories]
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([name, child]) => (
          <li key={name}>
            <Disclosure open>
              <DisclosureTrigger title={name}>
                <FolderIcon />
                <span className="diff-tree-label file-tree-label">{name}</span>
              </DisclosureTrigger>
              {render(child)}
            </Disclosure>
          </li>
        ))}
      {node.files.map((file) => (
        <li key={file.key}>
          <Button
            title={file.oldPath !== file.path ? `${file.oldPath} → ${file.path}` : file.path}
            aria-pressed={selected === file.key}
            aria-current={selected === file.key ? 'true' : undefined}
            onClick={() => onSelect(file)}
          >
            <FileIcon status={file.status[0]} statusLabel={labels[file.status[0]]} />
            <span className="diff-tree-label file-tree-label">{file.path.split('/').at(-1)}</span>
          </Button>
          {renderThreads(
            [...discussions.forFile(file.path).file, ...discussions.forFile(file.path).line],
            file,
          )}
        </li>
      ))}
    </ul>
  );
  return (
    <>
      {render(root)}
      {discussions.orphans.length > 0 && (
        <Disclosure open>
          <DisclosureTrigger>{t('Orphan comments')}</DisclosureTrigger>
          {renderThreads(discussions.orphans)}
        </Disclosure>
      )}
    </>
  );
}
