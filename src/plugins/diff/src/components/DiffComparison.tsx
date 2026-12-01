import { useLayoutEffect, useRef, useState } from 'react';
import { Input } from '../../../../components/Controls';
import { t } from '../../../../i18n';
import { FileTree } from './FileTree';
import { DiffSidebar } from './Sidebar';
import { DiffFile } from './DiffFile';
import { NewDiscussion } from './NewDiscussion';
import { DiffLoading } from '../loading-state';
import type { Comparison } from '../git';
import type { DiffController } from '../hooks/useDiffController';

/** Compose filename navigation, patch articles and orphan discussions around the retained viewport. */
export function DiffComparison({
  controller,
  comparison,
  visible,
}: {
  controller: DiffController;
  comparison: Comparison;
  visible: boolean;
}) {
  const {
    filter,
    setFilter,
    selection,
    select,
    viewer,
    loadingState,
    discussionIndex,
    discussion,
  } = controller;
  const tree = useRef<HTMLElement>(null);
  const [commentTarget, setCommentTarget] = useState<string>();
  useLayoutEffect(() => {
    if (!commentTarget) return;
    const element = [
      ...(viewer.current?.querySelectorAll<HTMLElement>('[data-comment-id]') ?? []),
    ].find((node) => node.dataset.commentId === commentTarget);
    if (element) {
      element.scrollIntoView({ block: 'center' });
      element.focus({ preventScroll: true });
    }
    setCommentTarget(undefined);
  }, [commentTarget, viewer]);
  const composer = <NewDiscussion controller={controller} />;
  const labels: Record<string, string> = {
    A: t('Added'),
    M: t('Modified'),
    D: t('Deleted'),
    R: t('Renamed'),
    T: t('Type changed'),
    C: t('Copied'),
    U: t('Unmerged'),
  };

  return (
    <div className="diff-layout">
      <DiffSidebar>
        <label>
          {t('Filter filenames')}
          <Input value={filter} onChange={(e) => setFilter(e.target.value)} />
        </label>
        <nav ref={tree} className="file-tree" aria-label={t('Changed files')}>
          <FileTree
            files={comparison.files.filter((f) =>
              `${f.oldPath}\n${f.path}`.toLowerCase().includes(filter.toLowerCase()),
            )}
            selection={selection}
            tree={tree}
            viewer={viewer}
            visible={visible}
            onSelect={select}
            labels={labels}
            discussions={discussionIndex}
            onComment={(_thread, commentId, file) => {
              if (file) {
                selection.set(file.key);
                controller.setReview([file.path], 'expanded', true);
              }
              setCommentTarget(commentId);
            }}
          />
        </nav>
        {!comparison.files.length && <p>{t('No changes.')}</p>}
      </DiffSidebar>
      <div ref={viewer} className="diff-viewer" tabIndex={0} aria-label={t('Unified diff')}>
        <DiffLoading.Provider value={loadingState}>
          <div className="diff-page">
            {comparison.files.map((file) => (
              <DiffFile
                controller={controller}
                comparison={comparison}
                file={file}
                labels={labels}
                composer={composer}
                key={JSON.stringify([
                  comparison.root,
                  comparison.config.mode,
                  comparison.config.baseRef,
                  comparison.config.targetRef,
                  file.key,
                ])}
              />
            ))}
            {discussionIndex.orphans.length > 0 && (
              <section>
                <h3>{t('Orphan comments')}</h3>
                {discussionIndex.orphans.map(discussion)}
              </section>
            )}
            {!comparison.files.length && <p>{t('No changes.')}</p>}
          </div>
        </DiffLoading.Provider>
      </div>
    </div>
  );
}
