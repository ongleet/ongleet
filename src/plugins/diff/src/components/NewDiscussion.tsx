import { useEffect, useState } from 'react';
import { AgentPicker } from '../../../../components/AgentPicker';
import { useAgentQueue } from '../../../../components/AgentQueuePanel';
import { preferredAgent } from '../../../../components/agent-recipient';
import { Button } from '../../../../components/Controls';
import { t } from '../../../../i18n';
import { SdkError } from '../../../../sdk';
import { Composer } from './Discussions';
import type { DiffController } from '../hooks/useDiffController';

/** Reject draft submission when its captured comparison revision is no longer current. */
export function NewDiscussion({ controller }: { controller: DiffController }) {
  const {
    compose,
    changeComments,
    comments,
    setCompose,
    loading,
    error,
    composeRevision,
    reviews,
    sessionId,
    targets,
    queueComment,
    setCommentError,
  } = controller;
  const [recipients, setRecipients] = useState<{ id: number; name: string }[]>([]);
  const [target, setTarget] = useState<number>();
  const [loadingTargets, setLoadingTargets] = useState(true);
  const queue = useAgentQueue(sessionId, target);
  const queueing =
    !queue ||
    queue.activity !== 'idle' ||
    queue.phase !== 'ready' ||
    !!queue.paused ||
    queue.items.length > 0;
  useEffect(() => {
    if (!compose) return;
    let active = true;
    const refresh = () => {
      setLoadingTargets(true);
      void targets()
        .then((list) => {
          if (!active) return;
          setRecipients(list);
          setTarget((current) =>
            list.some((agent) => agent.id === current) ? current : preferredAgent(list, sessionId),
          );
        })
        .catch((error) => {
          if (active) setCommentError(String(error));
        })
        .finally(() => {
          if (active) setLoadingTargets(false);
        });
    };
    refresh();
    window.addEventListener('focus', refresh);
    window.addEventListener('ongleet-agent-recipient', refresh);
    return () => {
      active = false;
      window.removeEventListener('focus', refresh);
      window.removeEventListener('ongleet-agent-recipient', refresh);
    };
  }, [compose, targets, sessionId, setCommentError]);
  function add(text: string) {
    return changeComments(() => {
      if (!compose || loading || error || composeRevision.current !== reviews.current.revision)
        throw new SdkError('revision_conflict', 'Comparison changed; reopen the comment control');
      return comments.add(compose, text, 'User');
    });
  }
  return (
    compose && (
      <div className="diff-discussion diff-new-thread">
        <p>
          {compose.path} · {compose.side ?? t('file')} {compose.line ?? ''}
        </p>
        <AgentPicker
          sessionId={sessionId}
          targets={recipients}
          target={target}
          onChange={setTarget}
          loading={loadingTargets}
        />
        <Composer
          autoFocus
          submit={(text) => {
            add(text);
            setCompose(undefined);
          }}
          sendDisabled={loadingTargets || target === undefined}
          queueing={queueing}
          send={(text) => {
            if (target === undefined) return;
            const ids = add(text);
            // Keep the saved comment available for retry if queue acceptance fails.
            void queueComment(ids.threadId, ids.commentId, target).catch((error) =>
              setCommentError(String(error)),
            );
            setCompose(undefined);
          }}
        />
        <Button onClick={() => setCompose(undefined)}>{t('Cancel')}</Button>
      </div>
    )
  );
}
