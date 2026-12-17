import { Ghostty } from 'ghostty-web';

// Share only immutable code. Each emulator needs its own allocator, including
// when a hidden terminal resizes or switches screens after a sibling closes.
export function createEngineLoader(url: string) {
  let module: Promise<WebAssembly.Module> | undefined;
  async function compile() {
    const response = await fetch(url);
    if (!response.ok) throw new Error(`Failed to fetch Ghostty WASM: ${response.status}`);
    return WebAssembly.compile(await response.arrayBuffer());
  }
  return async () => {
    module ??= compile().catch((error) => {
      module = undefined;
      throw error;
    });
    // Match ghostty-web 0.4.0's env.log import against this instance's memory.
    const instance = await WebAssembly.instantiate(await module, {
      env: {
        log(offset: number, length: number) {
          const memory = instance.exports.memory as WebAssembly.Memory;
          console.log(
            '[ghostty-vt]',
            new TextDecoder().decode(new Uint8Array(memory.buffer, offset, length)),
          );
        },
      },
    });
    return new Ghostty(instance);
  };
}
