import { memo } from 'react';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { useSdk } from '../../../sdk';

// Keep parsing independent of composer edits. Never load resources from a post.
export const MessageBody = memo(function MessageBody({
  text,
  onError,
}: {
  text: string;
  onError: (message: string) => void;
}) {
  const sdk = useSdk();
  return (
    <div className="meeting-room-text">
      <Markdown
        remarkPlugins={[remarkGfm]}
        components={{
          img: ({ alt }) => <>{alt}</>,
          a: ({ href, children }) =>
            href && /^https?:\/\//i.test(href) ? (
              <a
                href={href}
                title={href}
                onClick={(event) => {
                  event.preventDefault();
                  void sdk.desktop.openUrl(href).catch((error) => onError(String(error)));
                }}
              >
                {children}
              </a>
            ) : (
              <>{children}</>
            ),
          table: ({ children }) => (
            <div className="meeting-room-table">
              <table>{children}</table>
            </div>
          ),
        }}
      >
        {text}
      </Markdown>
    </div>
  );
});
