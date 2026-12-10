/** React and SDK hooks come from the host, including its single SDK context. */
export default function createPlugin({ React, sdk }) {
  const { createElement: h, useEffect, useState } = React;
  function Content({ tab, visible }) {
    const host = sdk.useSdk();
    const [counter, setCounter] = useState(null);
    const [error, setError] = useState('');
    useEffect(() => {
      let active = true;
      host.storage
        .read('tab')
        .then((value) => {
          if (active) setCounter(value ?? { version: 1, revision: 0, value: { count: 0 } });
        })
        .catch((error) => {
          if (active) setError(String(error));
        });
      return () => {
        active = false;
      };
    }, [host]);
    sdk.useTabInteractions({
      state: () => ({
        summary: 'Local counter',
        data: { count: counter?.value.count ?? 0 },
        observedAt: null,
        stale: !counter,
      }),
    });
    async function increment() {
      try {
        const next = await host.storage.replace('tab', counter.revision, 1, {
          count: counter.value.count + 1,
        });
        setCounter(next);
      } catch (error) {
        setError(String(error));
      }
    }
    return h(
      'section',
      { className: 'local-counter', hidden: !visible, 'data-tab': tab.id },
      h('h2', null, tab.config.caption || 'Local counter'),
      h(
        'button',
        { type: 'button', disabled: !counter, onClick: increment },
        `Count: ${counter?.value.count ?? '…'}`,
      ),
      error && h('p', { role: 'alert' }, error),
    );
  }
  function ConfigurationEditor({ value, onChange }) {
    return h(
      'label',
      null,
      'Configuration JSON',
      h('textarea', { value, onChange: (event) => onChange(event.target.value) }),
    );
  }
  return {
    Content,
    ConfigurationEditor,
    toDraft: (config) => JSON.stringify(config, null, 2),
    fromDraft: JSON.parse,
  };
}
