// Sends bodies to the decode worker; decodes small bodies, and everything where workers
// aren't available (tests), on the calling thread.

import {decodeBody, type DecodeInput, type Decoded} from "./decode";

/** Bodies up to this size are decoded inline: posting them to a worker costs more. */
const INLINE_LIMIT = 16 * 1024;

type Pending = {resolve: (d: Decoded) => void; reject: (e: Error) => void};

export class Decoder {
  #worker: Worker | null = null;
  #pending = new Map<number, Pending>();
  #nextId = 1;
  #useWorker: boolean;

  constructor(useWorker = typeof Worker !== "undefined") {
    this.#useWorker = useWorker;
  }

  #getWorker(): Worker | null {
    if (!this.#useWorker) {
      return null;
    }
    if (!this.#worker) {
      try {
        this.#worker = new Worker(new URL("./decode.worker.ts", import.meta.url), {type: "module"});
        this.#worker.onmessage = (event: MessageEvent<{id: number; result?: Decoded; error?: string}>) => {
          const {id, result, error} = event.data;
          const pending = this.#pending.get(id);
          this.#pending.delete(id);
          if (!pending) {
            return;
          }
          if (result) {
            pending.resolve(result);
          } else {
            pending.reject(new Error(error ?? "decode failed"));
          }
        };
        this.#worker.onerror = () => {
          // A broken worker: fall back to inline decoding for the rest of the session.
          this.#useWorker = false;
          this.#worker = null;
          for (const pending of this.#pending.values()) {
            pending.reject(new Error("decode worker failed"));
          }
          this.#pending.clear();
        };
      } catch {
        this.#useWorker = false;
        return null;
      }
    }
    return this.#worker;
  }

  decode(input: DecodeInput): Promise<Decoded> {
    const worker = input.bytes.length > INLINE_LIMIT ? this.#getWorker() : null;
    if (!worker) {
      return decodeBody(input);
    }
    const id = this.#nextId++;
    return new Promise<Decoded>((resolve, reject) => {
      this.#pending.set(id, {resolve, reject});
      // Transfer the buffer: the store drops its copy right after anyway.
      const bytes = input.bytes.slice();
      worker.postMessage({id, input: {...input, bytes}}, [bytes.buffer]);
    }).catch(() => decodeBody(input));
  }

  dispose(): void {
    this.#worker?.terminate();
    this.#worker = null;
    this.#pending.clear();
  }
}
