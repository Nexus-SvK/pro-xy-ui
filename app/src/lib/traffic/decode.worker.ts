// Decodes bodies off the main thread: gunzip and JSON formatting of large bodies.
import {decodeBody, type DecodeInput} from "./decode";

self.onmessage = async (event: MessageEvent<{id: number; input: DecodeInput}>) => {
  const {id, input} = event.data;
  try {
    const result = await decodeBody(input);
    self.postMessage({id, result});
  } catch (e) {
    self.postMessage({id, error: e instanceof Error ? e.message : String(e)});
  }
};
