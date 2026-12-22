import { useEffect, useRef, useState } from "react";
import type { Flow } from "@/lib/api-types";

export type StreamStatus = "idle" | "connecting" | "open" | "error";

/**
 * Subscribes to the relay's server-sent flow stream while `enabled` is true.
 * Incoming flows are batched and delivered to `onFlows` at most every `flushMs`
 * so a busy cluster does not re-render the table on every event.
 */
export function useFlowStream(
  url: string,
  enabled: boolean,
  onFlows: (flows: Flow[]) => void,
  flushMs = 500,
): StreamStatus {
  const [status, setStatus] = useState<StreamStatus>("idle");
  const onFlowsRef = useRef(onFlows);
  onFlowsRef.current = onFlows;

  useEffect(() => {
    if (!enabled || typeof EventSource === "undefined") {
      setStatus("idle");
      return;
    }
    setStatus("connecting");
    const source = new EventSource(url);
    let buffer: Flow[] = [];

    const flush = () => {
      if (!buffer.length) return;
      const batch = buffer;
      buffer = [];
      onFlowsRef.current(batch);
    };
    const timer = setInterval(flush, flushMs);

    source.onopen = () => setStatus("open");
    source.onerror = () => {
      // EventSource reconnects on its own unless the server closed for good.
      setStatus(source.readyState === EventSource.CLOSED ? "error" : "connecting");
    };
    source.addEventListener("flow", (event) => {
      try {
        buffer.push(JSON.parse((event as MessageEvent<string>).data) as Flow);
      } catch {
        /* ignore malformed events */
      }
    });
    source.addEventListener("ping", () => setStatus("open"));

    return () => {
      clearInterval(timer);
      buffer = [];
      source.close();
    };
  }, [url, enabled, flushMs]);

  return status;
}
