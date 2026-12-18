import type { Backend, OutputStream } from './backend';

type Handler = (event: { payload: unknown }) => void;
const listeners = new Map<string, Set<Handler>>();
const outputs = new Map<number, { attachment: unknown; channel: OutputStream<unknown> }>();
let socket: WebSocket;
let sequence = 0;
let connected = false;
type Job = {
  command: string;
  args: Record<string, unknown>;
  resolve: (v: unknown) => void;
  reject: (error: unknown) => void;
};
function lane(limit: number, capacity: number) {
  const queue: Job[] = [];
  const active = new Map<number, Job>();
  function drain() {
    while (queue.length && active.size < limit) {
      const job = queue.shift()!;
      const { command, args } = job;
      const id = ++sequence;
      try {
        if (
          !connected ||
          socket.readyState !== WebSocket.OPEN ||
          socket.bufferedAmount > 32 * 1024 * 1024
        )
          throw Error('Web connection unavailable');
        if (command === 'sdk_pty_connect' || command === 'sdk_detach') {
          for (const [route, output] of outputs)
            if (output.attachment === args.attachment) outputs.delete(route);
          if (command === 'sdk_pty_connect') {
            outputs.set(id, {
              attachment: args.attachment,
              channel: args.output as OutputStream<unknown>,
            });
            args.output = undefined;
            args.terminalProtocol = 2;
            args.windowed = true;
          }
        }
        socket.send(JSON.stringify({ Call: [id, command, args] }));
        active.set(id, job);
      } catch (e) {
        outputs.delete(id);
        job.reject(e);
      }
    }
  }
  return {
    push(job: Job) {
      if (queue.length >= capacity) job.reject(Error('Request queue full'));
      else {
        queue.push(job);
        drain();
      }
    },
    reply(id: number, result: { Ok?: unknown; Err?: unknown }) {
      const job = active.get(id);
      if (!job) return;
      active.delete(id);
      if ('Err' in result) {
        outputs.delete(id);
        job.reject(result.Err);
      } else job.resolve(result.Ok);
      drain();
    },
    disconnect() {
      for (const job of [...queue, ...active.values()]) job.reject(Error('Disconnected'));
      queue.length = 0;
      active.clear();
    },
  };
}
const ordinary = lane(40, 1024),
  input = lane(8, 128),
  control = lane(8, 256);
const lanes = [ordinary, input, control];
export const web: Backend = {
  stream: () => ({ onmessage: () => {} }),
  async listen(event, handler) {
    const set = listeners.get(event) ?? new Set<Handler>();
    listeners.set(event, set);
    set.add(handler as Handler);
    return () => {
      set.delete(handler as Handler);
      if (!set.size) listeners.delete(event);
    };
  },
  invoke<T>(command: string, args: Record<string, unknown> = {}) {
    const op = (args.request as { operation?: string })?.operation;
    const target =
      op === 'input'
        ? input
        : op === 'acknowledge' ||
            op === 'cancel' ||
            op === 'httpCancel' ||
            command === 'sdk_interaction_reply' ||
            command === 'sdk_interaction_register'
          ? control
          : ordinary;
    return new Promise<T>((resolve, reject) =>
      target.push({ command, args: { ...args }, resolve: (v) => resolve(v as T), reject }),
    );
  },
};
function status(message: string, retry = false) {
  let panel = document.getElementById('web-status');
  if (!panel) {
    panel = document.createElement('div');
    panel.id = 'web-status';
    panel.setAttribute('role', 'alert');
    document.body.append(panel);
  }
  panel.textContent = message;
  if (retry) {
    const button = document.createElement('button');
    button.textContent = navigator.language.startsWith('fr') ? 'Réessayer' : 'Retry';
    button.onclick = () => location.reload();
    panel.append(' ', button);
  }
}
export async function connectWeb(render: () => void) {
  const access = new URLSearchParams(location.hash.slice(1)).get('access');
  history.replaceState(null, '', '/');
  status('Connecting to Ongleet…');
  try {
    if (access) {
      const response = await fetch('/access', {
        method: 'POST',
        body: access,
        signal: AbortSignal.timeout(10000),
      });
      if (!response.ok) {
        status('Link expired or already used. Press Enter in SSH for another link.');
        return;
      }
      sessionStorage.setItem('ongleet', await response.text());
    }
    const key = sessionStorage.getItem('ongleet');
    if (!key) {
      status('Open the link printed by Ongleet in SSH.');
      return;
    }
    socket = new WebSocket('ws://' + location.host + '/ws', ['ongleet-v1', key]);
    socket.binaryType = 'arraybuffer';
    let busy = false;
    const heartbeat = setInterval(() => {
      if (connected && socket.readyState === WebSocket.OPEN) socket.send('alive');
    }, 15000);
    socket.onmessage = ({ data }) => {
      if (data instanceof ArrayBuffer) {
        const view = new DataView(data);
        const route = Number(view.getBigUint64(4));
        outputs.get(route)?.channel.onmessage({
          type: 'data',
          seq: Number(view.getBigUint64(12)),
          bytes: Array.from(new Uint8Array(data, 20)),
        });
        return;
      }
      const frame = JSON.parse(data);
      if (frame.Accepted === 1) {
        connected = true;
        status('Restoring workspace…');
        render();
      } else if (frame === 'Busy' || frame === 'Retry') {
        busy = true;
        status(
          navigator.language.startsWith('fr')
            ? 'Ongleet est déjà ouvert.'
            : 'Ongleet is already open.',
          true,
        );
      } else if (frame.Reply) {
        for (const channel of lanes) channel.reply(frame.Reply[0], frame.Reply[1]);
      } else if (frame.Event) {
        const [name, payload] = frame.Event;
        listeners.get(name)?.forEach((fn) => fn({ payload }));
      } else if (frame.Output) outputs.get(frame.Output[0])?.channel.onmessage(frame.Output[1]);
      else if (frame === 'Exit') socket.close();
    };
    socket.onclose = () => {
      clearInterval(heartbeat);
      if (!busy)
        status(
          connected
            ? 'SSH connection lost. Pending input will not be resent.'
            : 'Session expired or tunnel unavailable. Check SSH and open a fresh link.',
          true,
        );
      connected = false;
      outputs.clear();
      lanes.forEach((channel) => channel.disconnect());
    };
    window.addEventListener('pagehide', () => socket.close());
  } catch {
    status('Cannot reach Ongleet. Check the SSH tunnel.', true);
  }
}
export function restored() {
  if (connected) document.getElementById('web-status')?.remove();
}
