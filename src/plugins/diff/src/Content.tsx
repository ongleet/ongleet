import { isTypingTarget, adjacent } from '../../../keyboard';
import { TabPanel } from '../../../components/Controls';
import { t } from '../../../i18n';
import type { PluginContentProps } from '../../types';
import { useDiffController } from './hooks/useDiffController';
import { useDiffInteractions } from './hooks/useDiffInteractions';
import { DiffToolbar } from './components/DiffToolbar';
import { DiffComparison } from './components/DiffComparison';
import { DiffStatusBar } from './components/DiffStatusBar';
import 'react-diff-view/style/index.css';
import '../assets/diff.css';
import '../../../components/file-tree.css';

/** Compose the Diff tab while keeping its controller alive across visibility changes. */
export function DiffContent(props: PluginContentProps) {
  const { tab, session, visible } = props;
  const controller = useDiffController(props);
  useDiffInteractions(controller);
  const { comparison, commentError, comments, tagError, error, discussion, filter, loading } =
    controller;
  return (
    <TabPanel
      onKeyDown={(event) => {
        if (
          event.defaultPrevented ||
          event.nativeEvent.isComposing ||
          event.ctrlKey ||
          event.metaKey ||
          event.shiftKey ||
          isTypingTarget(event.target)
        )
          return;
        const key = event.key.toLowerCase();
        const navigate = event.altKey && (key === 'arrowdown' || key === 'arrowup');
        if (!navigate && (event.altKey || !['v', 'enter', '/'].includes(key))) return;
        // Preserve Enter activation on buttons and links.
        if (key === 'enter' && (event.target as Element).closest('button, a, summary, input'))
          return;
        if (key === '/') {
          event.preventDefault();
          event.currentTarget.querySelector<HTMLInputElement>('.diff-layout input')?.focus();
          return;
        }
        if (!comparison || loading || error) return;
        const files = comparison.files.filter((file) =>
          `${file.oldPath}\n${file.path}`.toLowerCase().includes(filter.toLowerCase()),
        );
        const index = files.findIndex((file) => file.key === controller.selection.getSnapshot());
        const file = navigate ? adjacent(files, index, key === 'arrowdown' ? 1 : -1) : files[index];
        if (!file) return;
        event.preventDefault();
        if (navigate) controller.select(file);
        else if (!event.repeat) {
          const state = controller.reviews.current.get(file.key);
          const field = key === 'v' ? 'viewed' : 'expanded';
          if (
            field === 'viewed' &&
            (!controller.patches[file.key]?.text || controller.patches[file.key]?.error)
          )
            return;
          controller.setReview(
            [file.path],
            field,
            !state[field],
            controller.reviews.current.revision,
          );
        }
      }}
      hidden={!visible}
      className="plugin-panel diff-panel"
      id={`tab-panel-${tab.id}`}
      aria-labelledby={`tab-${tab.id}`}
    >
      <DiffToolbar
        controller={controller}
        sessionId={session.id}
        tabId={tab.id}
        visible={visible}
      />
      {(commentError || comments.error) && <p role="alert">{commentError || comments.error}</p>}
      {tagError && (
        <p role="alert">
          {t('Could not update the session change count: ')}
          {tagError}
        </p>
      )}
      {error && (
        <p role="alert">
          {error}
          {t(' Check the folder, Git installation and revision expressions, then Compare again.')}
        </p>
      )}
      {!comparison && comments.threads.length > 0 && (
        <section>
          <h3>{t('Saved comments · comparison unavailable')}</h3>
          {comments.threads.map(discussion)}
        </section>
      )}

      {comparison && (
        <DiffComparison controller={controller} comparison={comparison} visible={visible} />
      )}
      {comparison && (
        <DiffStatusBar comparison={comparison} filter={filter} loading={loading} error={error} />
      )}
    </TabPanel>
  );
}
