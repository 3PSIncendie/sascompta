import { useEffect, useRef } from "react";
import {
  dispatchHectorWake,
  HECTOR_COMMAND_LISTEN_END,
  HECTOR_COMMAND_LISTEN_START,
  speechRecognitionAvailable,
  startHectorWakeListening,
  stopSpeaking,
} from "../lib/brain";

interface Props {
  /** Workspace ouvert — écoute « bonjour Hector » sur tout l’app. */
  enabled: boolean;
  /** Ouvre l’écran Hector ; le détail wake part via event. */
  onActivate: () => void;
}

/**
 * Hotword global : dès « bonjour Hector », ouvre Hector et lance le tour vocal.
 * Se met en pause pendant l’écoute de commande (anti collision Web Speech).
 */
export function HectorWakeListener({ enabled, onActivate }: Props) {
  const stopRef = useRef<(() => void) | null>(null);
  const pausedRef = useRef(false);
  const onActivateRef = useRef(onActivate);
  onActivateRef.current = onActivate;

  useEffect(() => {
    if (!enabled || !speechRecognitionAvailable()) {
      stopRef.current?.();
      stopRef.current = null;
      return;
    }

    const start = () => {
      if (pausedRef.current || stopRef.current) return;
      const handle = startHectorWakeListening({
        onWake: (remainder) => {
          stopSpeaking();
          // Pause immédiate pour laisser la place à l’écoute commande.
          pausedRef.current = true;
          stopRef.current?.();
          stopRef.current = null;
          onActivateRef.current();
          dispatchHectorWake(remainder);
        },
      });
      stopRef.current = handle?.stop ?? null;
    };

    const onCommandStart = () => {
      pausedRef.current = true;
      stopRef.current?.();
      stopRef.current = null;
    };
    const onCommandEnd = () => {
      pausedRef.current = false;
      start();
    };

    window.addEventListener(HECTOR_COMMAND_LISTEN_START, onCommandStart);
    window.addEventListener(HECTOR_COMMAND_LISTEN_END, onCommandEnd);
    start();

    return () => {
      window.removeEventListener(HECTOR_COMMAND_LISTEN_START, onCommandStart);
      window.removeEventListener(HECTOR_COMMAND_LISTEN_END, onCommandEnd);
      stopRef.current?.();
      stopRef.current = null;
    };
  }, [enabled]);

  return null;
}
