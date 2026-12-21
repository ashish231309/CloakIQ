import { useEffect, useRef, useState, useCallback } from "react";
import { useStore } from "../store/useStore";
import type { TranscriptSegment } from "../store/useStore";

export interface ChatMessage {
  id: string;
  source: "system";
  text: string;
  timestamp: number;
}

const rawChunkerCode = `
class RawChunker extends AudioWorkletProcessor {
  constructor(options) {
    super();
    this.batch = [];
    this.batchSize = 0;
    // Frames are sent once this many samples have accumulated. 160 samples at
    // 16 kHz is a 10 ms frame — the size the speech model expects. The
    // old path sent 4,800 samples (100 ms at 48 kHz).
    this.TARGET_SAMPLES = (options && options.processorOptions && options.processorOptions.target) || 4800;
  }
  process(inputs) {
    const input = inputs[0];
    if (!input || !input.length || !input[0]) return true;
    const channelCount = input.length;
    const frameLength = input[0].length;
    const mono = new Float32Array(frameLength);
    for (let i = 0; i < frameLength; i++) {
      let sample = 0;
      for (let c = 0; c < channelCount; c++) {
        sample += input[c][i] || 0;
      }
      mono[i] = sample / channelCount;
    }
    this.batch.push(mono);
    this.batchSize += mono.length;
    if (this.batchSize >= this.TARGET_SAMPLES) {
      const int16 = new Int16Array(this.batchSize);
      let offset = 0;
      for (const f of this.batch) {
        for (let i = 0; i < f.length; i++) {
          const s = Math.max(-1, Math.min(1, f[i]));
          int16[offset++] = s < 0 ? s * 0x8000 : s * 0x7fff;
        }
      }
      this.port.postMessage({ type: 'audio', buffer: int16.buffer }, [int16.buffer]);
      this.batch = [];
      this.batchSize = 0;
    }
    return true;
  }
}
registerProcessor('raw-chunker', RawChunker);
`;

// Fix: sanitize transcript to prevent XSS — strip HTML tags and control chars
function sanitizeText(text: string): string {
  return String(text)
    .replace(/<[^>]*>/g, "")
    .replace(/[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]/g, "")
    .trim();
}

/** How many finalised segments of speech are kept for one session. */
export const TRANSCRIPT_LIMIT = 400;

/** What the engine reported about the words of the current utterance. */
export interface SpeechMeta {
  /** Average confidence of the finalised words, 0..1; null when unknown. */
  confidence: number | null;
  /** How many finalised words the average is over. */
  words: number;
}

const NO_META: SpeechMeta = { confidence: null, words: 0 };

export function useInterviewAudio() {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  // Every finalised stretch of speech with the time it arrived, kept
  // for the transcript export and the notes written after the call.
  const [transcript, setTranscript] = useState<TranscriptSegment[]>([]);
  const [liveText, setLiveText] = useState("");
  // The finalised words and the words still being spoken are kept apart so
  // the transcript can show partials lighter, and so the auto-answer trigger
  // can refuse to fire on partial-only text.
  const [liveFinal, setLiveFinal] = useState("");
  const [livePartial, setLivePartial] = useState("");
  // The socket dropped and a reconnect is in progress.
  const [reconnecting, setReconnecting] = useState(false);
  const [isRecording, setIsRecording] = useState(false);
  const [logs, setLogs] = useState<string[]>([]);
  const [isModelReady, setIsModelReady] = useState(false);
  const [statusWarning, setStatusWarning] = useState("");
  // Counts the engine's own "the speaker has stopped" signals
  // (Deepgram's UtteranceEnd message and speech_final on a final result).
  // Home.tsx watches this to start the answer instead of waiting on a timer.
  const [endOfSpeech, setEndOfSpeech] = useState(0);
  // Counts the engine's "the speaker has started again" signals (Deepgram's
  // SpeechStarted voice-activity event). It arrives before the new words do,
  // so a question that looked finished is not answered mid-sentence.
  const [speechStarted, setSpeechStarted] = useState(0);
  // How sure the engine is about the words of the current utterance.
  const [speechMeta, setSpeechMeta] = useState<SpeechMeta>(NO_META);
  const downloadProgress = null;

  const wsRef = useRef<WebSocket | null>(null);
  const dgAccumulatedRef = useRef<string>("");
  const dgPendingRef = useRef<ArrayBuffer[]>([]);
  // Running totals behind speechMeta, reset whenever the utterance does.
  const dgConfidenceRef = useRef<{ sum: number; count: number }>({ sum: 0, count: 0 });
  const resetMeta = useCallback(() => {
    dgConfidenceRef.current = { sum: 0, count: 0 };
    setSpeechMeta(NO_META);
  }, []);

  // Fix: separate refs for each resource — reliable cleanup
  const streamsRef = useRef<MediaStream[]>([]);
  const audioCtxRef = useRef<AudioContext | null>(null);
  const workletUrlRef = useRef<string | null>(null);
  // Fix: isMounted guard prevents setState after unmount
  const isRecordingRef = useRef(false);
  const isMountedRef = useRef(false);
  const reconnectTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const reconnectAttemptsRef = useRef(0);
  const MAX_RECONNECT_ATTEMPTS = 6;
  // Deepgram closes a stream that carries no audio for about ten seconds,
  // so a keepalive goes out every ten seconds while the socket is open.
  const keepaliveTimerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  // Resolves when the final result after a Finalize message arrives.
  const finalizeWaiterRef = useRef<(() => void) | null>(null);
  // The words the engine has not finalised yet (the latest interim result).
  const dgPartialRef = useRef("");
  // Set while the hook itself is closing the socket, so onclose does not treat
  // that as a dropped connection.
  const closingRef = useRef(false);
  // Opens a socket for the current capture; lets the language switch
  // re-open one without touching the audio.
  const connectRef = useRef<(() => void) | null>(null);

  const deepgramApiKey = useStore(
    (s) => s.settings.deepgramApiKey ?? import.meta.env.VITE_DEEPGRAM_API_KEY ?? ""
  );
  const deepgramLanguage = useStore((s) => s.settings.deepgramLanguage ?? "");
  // Read at connect time, so a language switched mid-call is the one the
  // new socket is opened with.
  const deepgramLanguageRef = useRef(deepgramLanguage);
  deepgramLanguageRef.current = deepgramLanguage;
  // Capture at 16 kHz in 10 ms frames. Falls back to the old path
  // automatically when the browser refuses a 16 kHz AudioContext.
  const audio16k = useStore((s) => s.settings.audio16k ?? true);

  // Watches for total silence right after starting — the #1 hard-to-diagnose
  // complaint cluster is "mic/audio not working", and system-audio loopback
  // (not a real microphone — see below) is a Windows OS-level capture of
  // whatever the DEFAULT PLAYBACK device is. If a headset is connected but
  // Windows or the calling app (Zoom/Meet/Teams) is actually routing audio
  // through a different device/role (e.g. the headset became the default
  // *communications* device but not the default *playback* device), loopback
  // silently captures nothing — no error, just an empty transcript forever.
  // This can't be fixed from inside the app (no browser/Electron API exposes
  // which physical output loopback is tied to, or lets us pick one), so the
  // best available fix is surfacing an actionable warning instead of silence.
  const hasHeardAudioRef = useRef(false);
  const silenceWatchdogRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const addLog = useCallback((msg: string) => {
    // Fix: sanitize log messages — prevent log injection
    const safeMsg = String(msg).replace(/[\r\n]/g, " ").slice(0, 300);
    setLogs((prev) => [...prev.slice(-49), `${new Date().toLocaleTimeString()} - ${safeMsg}`]);
  }, []);

  // Fix: cleanup on unmount — prevents memory leak
  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
      isRecordingRef.current = false;
      performCleanup();
    };
  }, []);

  useEffect(() => {
    if (!deepgramApiKey) {
      setIsModelReady(false);
      addLog("[ERROR] Deepgram API Key missing. Add it in Settings.");
    } else {
      setIsModelReady(true);
      addLog("Deepgram ready ⚡");
    }
  }, [deepgramApiKey, addLog]);

  const stopKeepalive = () => {
    if (keepaliveTimerRef.current) {
      clearInterval(keepaliveTimerRef.current);
      keepaliveTimerRef.current = null;
    }
  };

  const performCleanup = () => {
    if (silenceWatchdogRef.current) {
      clearTimeout(silenceWatchdogRef.current);
      silenceWatchdogRef.current = null;
    }
    if (reconnectTimerRef.current) {
      clearTimeout(reconnectTimerRef.current);
      reconnectTimerRef.current = null;
    }
    stopKeepalive();
    reconnectAttemptsRef.current = 0;
    // Close WebSocket cleanly
    if (wsRef.current) {
      closingRef.current = true;
      wsRef.current.onmessage = null;
      wsRef.current.onerror = null;
      wsRef.current.onclose = null;
      if (
        wsRef.current.readyState === WebSocket.OPEN ||
        wsRef.current.readyState === WebSocket.CONNECTING
      ) {
        wsRef.current.close();
      }
      wsRef.current = null;
      closingRef.current = false;
    }
    // Stop all media tracks
    streamsRef.current.forEach((s) => {
      try { s.getTracks().forEach((t) => t.stop()); } catch { /* ignore */ }
    });
    streamsRef.current = [];
    // Close AudioContext
    if (audioCtxRef.current) {
      try { audioCtxRef.current.close(); } catch { /* ignore */ }
      audioCtxRef.current = null;
    }
    // Revoke blob URL
    if (workletUrlRef.current) {
      try { URL.revokeObjectURL(workletUrlRef.current); } catch { /* ignore */ }
      workletUrlRef.current = null;
    }
    dgPendingRef.current = [];
  };

  // Returns whether capture actually started — Home.tsx used to fire-and-forget
  // this and optimistically flip liveActive=true regardless, so a failure here
  // (getDisplayMedia rejecting, zero audio tracks) left the UI stuck showing
  // "Listening…" forever with no error, since only this hook's internal
  // (unrendered) log array recorded what happened.
  const startInterview = async (): Promise<boolean> => {
    if (!isModelReady) { addLog("Cannot start: Deepgram key missing."); return false; }
    isRecordingRef.current = true;
    hasHeardAudioRef.current = false;
    setStatusWarning("");
    if (isMountedRef.current) setIsRecording(true);
    addLog("Starting audio capture (Zoom/Meet/Teams supported)...");

    try {
      const displayStream = await (navigator.mediaDevices as any).getDisplayMedia({
        video: true,
        audio: {
          echoCancellation: false,
          noiseSuppression: false,
          autoGainControl: false,
          channelCount: 2,
        },
      });

      displayStream.getVideoTracks().forEach((t: MediaStreamTrack) => t.stop());

      const audioTracks = displayStream.getAudioTracks();
      if (!audioTracks.length) {
        // There is no OS share picker anymore (the app resolves this
        // automatically via useSystemPicker:false in the main process) — this
        // used to tell users to check a box that no longer appears on screen.
        throw new Error(
          "No system audio track available. Make sure something is actually set as your Windows default playback device (Settings > Sound)."
        );
      }

      const sysStream = new MediaStream(audioTracks);
      // Fix: store streams separately for reliable cleanup
      streamsRef.current = [sysStream, displayStream];
      addLog(`✔ System audio captured — ${sanitizeText(audioTracks[0].label || "loopback")}`);
      addLog("Tip: keep Zoom/Meet/Teams output on the same Windows default speaker/headset.");

      let audioCtx: AudioContext;
      let targetSamples = 4800;
      if (audio16k) {
        try {
          audioCtx = new window.AudioContext({ sampleRate: 16000 });
          if (audioCtx.sampleRate === 16000) {
            targetSamples = 160;
          } else {
            // The browser ignored the requested rate: close it and use the
            // default path rather than send audio labelled with the wrong rate.
            addLog(`[WARNING] AudioContext ignored 16 kHz (got ${audioCtx.sampleRate} Hz) — using the default path.`);
            try { await audioCtx.close(); } catch { /* ignore */ }
            audioCtx = new window.AudioContext();
          }
        } catch {
          addLog("[WARNING] 16 kHz AudioContext refused — using the default path.");
          audioCtx = new window.AudioContext();
        }
      } else {
        audioCtx = new window.AudioContext();
      }
      audioCtxRef.current = audioCtx;
      if (audioCtx.state === "suspended") await audioCtx.resume();
      addLog(`Audio: ${audioCtx.sampleRate} Hz in ${Math.round((targetSamples / audioCtx.sampleRate) * 1000)} ms frames`);

      const blob = new Blob([rawChunkerCode], { type: "application/javascript" });
      const workletUrl = URL.createObjectURL(blob);
      workletUrlRef.current = workletUrl;
      await audioCtx.audioWorklet.addModule(workletUrl);

      const connectWebSocket = () => {
        if (!isMountedRef.current || !isRecordingRef.current) return;
        // A reconnect starts a fresh stream: any attempt number above zero is
        // a retry, and the first connection of a session must not reset
        // anything the user is already looking at.
        const isRetry = reconnectAttemptsRef.current > 0;
        const paramsObj: Record<string, string> = {
          model: "nova-2",
          smart_format: "true",
          encoding: "linear16",
          sample_rate: String(audioCtx.sampleRate),
          channels: "1",
          interim_results: "true",
          // Deepgram advises at least 1000 ms (interim results arrive about
          // once a second); 1100 ms is the earliest value that does not cut
          // off a speaker who pauses mid-question.
          utterance_end_ms: "1100",
          endpointing: "300",
          vad_events: "true",
          no_delay: "true",
        };
        // Omitted entirely unless the user explicitly set one in Settings —
        // Deepgram defaults to English when this is absent, so leaving it out
        // keeps today's behavior unchanged for everyone who hasn't opted in.
        if (deepgramLanguageRef.current) paramsObj.language = deepgramLanguageRef.current;
        const params = new URLSearchParams(paramsObj);

        const ws = new WebSocket(
          `wss://api.deepgram.com/v1/listen?${params}`,
          ["token", deepgramApiKey]
        );
        wsRef.current = ws;

        ws.onopen = () => {
          if (!isMountedRef.current || !isRecordingRef.current) { ws.close(); return; }
          reconnectAttemptsRef.current = 0;
          setReconnecting(false);
          addLog(isRetry ? "Deepgram WebSocket reconnected ✔" : "Deepgram WebSocket connected ✔");
          if (isRetry) {
            // Audio buffered for the dead socket would be transcribed a
            // second time by the new one, and words already on screen would
            // be duplicated. Start from a clean accumulator.
            dgAccumulatedRef.current = "";
            dgPartialRef.current = "";
            dgPendingRef.current = [];
            setLiveText("");
            setLiveFinal("");
            setLivePartial("");
            resetMeta();
          }
          for (const c of dgPendingRef.current) ws.send(c);
          dgPendingRef.current = [];
          stopKeepalive();
          keepaliveTimerRef.current = setInterval(() => {
            if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "KeepAlive" }));
          }, 10000);
        };

        ws.onmessage = (ev) => {
          if (!isMountedRef.current) return;
          try {
            const data = JSON.parse(ev.data);
            if (data.type === "UtteranceEnd") {
              // The engine's own end-of-speech signal — used to be ignored.
              setEndOfSpeech((n) => n + 1);
              return;
            }
            if (data.type === "SpeechStarted") {
              // Voice activity: someone has started talking again. No words
              // yet — that is the point, it arrives before the transcript.
              setSpeechStarted((n) => n + 1);
              return;
            }
            if (data.type === "SpeechEnded") return;
            const alt = data.channel?.alternatives?.[0];
            const rawTranscript = alt?.transcript;
            if (!rawTranscript?.trim()) return;
            const transcript = sanitizeText(rawTranscript);
            if (!transcript) return;
            const acc = dgAccumulatedRef.current;
            if (data.is_final) {
              const newAcc = acc + (acc ? " " : "") + transcript;
              dgAccumulatedRef.current = newAcc;
              // The engine's own confidence in these words, averaged over the
              // utterance so far. The question detector uses it to ask for a
              // clearer question when the words themselves are in doubt.
              const words: Array<{ confidence?: number }> = Array.isArray(alt?.words) ? alt.words : [];
              for (const w of words) {
                if (typeof w?.confidence === "number") {
                  dgConfidenceRef.current.sum += w.confidence;
                  dgConfidenceRef.current.count += 1;
                }
              }
              const { sum, count } = dgConfidenceRef.current;
              setSpeechMeta({ confidence: count ? sum / count : null, words: count });
              if (transcript.trim()) {
                const segment = { at: Date.now(), text: transcript.trim() };
                setTranscript((prev) => [...prev, segment].slice(-TRANSCRIPT_LIMIT));
              }
              dgPartialRef.current = "";
              setLiveFinal(newAcc);
              setLivePartial("");
              setLiveText(newAcc);
              // The final result a Finalize message asked for.
              finalizeWaiterRef.current?.();
            } else {
              dgPartialRef.current = transcript;
              setLivePartial(transcript);
              setLiveText(acc + (acc ? " " : "") + transcript);
            }
            // speech_final marks the end of an utterance as the engine sees it
            // (it fires once endpointing has closed the final segment).
            if (data.speech_final) setEndOfSpeech((n) => n + 1);
          } catch { /* malformed JSON — ignore */ }
        };

        ws.onerror = () => {
          if (isMountedRef.current && isRecordingRef.current) {
            addLog("[WARNING] Deepgram connection error. Reconnecting in 3s...");
          }
        };

        ws.onclose = () => {
          stopKeepalive();
          // Any close that is not the hook's own means the connection is gone
          // (the server can close a stream cleanly too, for instance when it
          // has been idle), so it is treated as a drop and re-opened.
          if (!isMountedRef.current || !isRecordingRef.current || closingRef.current) return;
          reconnectAttemptsRef.current += 1;
          setReconnecting(true);
          if (reconnectAttemptsRef.current > MAX_RECONNECT_ATTEMPTS) {
            addLog(`[ERROR] Deepgram connection lost after ${MAX_RECONNECT_ATTEMPTS} retries. Stopping — check your network/API key and press Start again.`);
            isRecordingRef.current = false;
            if (isMountedRef.current) { setIsRecording(false); setReconnecting(false); }
            return;
          }
          // Capped exponential backoff (3s, 6s, 12s... up to 30s) instead of a
          // fixed 3s retry forever, which just hammered a dead connection.
          const delay = Math.min(30000, 3000 * 2 ** (reconnectAttemptsRef.current - 1));
          addLog(`Deepgram WebSocket closed. Retrying in ${Math.round(delay / 1000)}s (attempt ${reconnectAttemptsRef.current}/${MAX_RECONNECT_ATTEMPTS})...`);
          reconnectTimerRef.current = setTimeout(() => {
            if (isMountedRef.current && isRecordingRef.current) {
              connectWebSocket();
            }
          }, delay);
        };
      };

      connectWebSocket();
      connectRef.current = connectWebSocket;

      // If nothing above a near-silent noise floor has come through within
      // 12s of starting, the loopback capture is very likely tapping a
      // device the interviewer's audio isn't actually playing through (see
      // the note on hasHeardAudioRef above) — tell the user instead of
      // leaving them staring at an empty "Listening…" transcript.
      silenceWatchdogRef.current = setTimeout(() => {
        if (!isRecordingRef.current || hasHeardAudioRef.current) return;
        const msg = "No system audio detected for 12s. If you're using headphones/a headset, open Windows Sound Settings and make sure it's set as your DEFAULT output device (not just default communication device) — then press Start again.";
        addLog(`[WARNING] ${msg}`);
        if (isMountedRef.current) setStatusWarning(msg);
      }, 12000);

      const source = audioCtx.createMediaStreamSource(sysStream);
      const voiceBoost = audioCtx.createGain();
      voiceBoost.gain.value = 2.6;
      const compressor = audioCtx.createDynamicsCompressor();
      compressor.threshold.value = -42;
      compressor.knee.value = 28;
      compressor.ratio.value = 8;
      compressor.attack.value = 0.003;
      compressor.release.value = 0.18;
      const workletNode = new AudioWorkletNode(audioCtx, "raw-chunker", {
        processorOptions: { target: targetSamples },
      });
      const sink = audioCtx.createGain();
      sink.gain.value = 0;
      source.connect(voiceBoost);
      voiceBoost.connect(compressor);
      compressor.connect(workletNode);
      workletNode.connect(sink);
      sink.connect(audioCtx.destination);

      workletNode.port.onmessage = (e) => {
        if (e.data.type !== "audio") return;
        const buf = e.data.buffer as ArrayBuffer;

        // Cheap silence check for the watchdog above — only runs until the
        // first real signal is seen, then never again (no per-chunk cost for
        // the rest of the session).
        if (!hasHeardAudioRef.current) {
          const samples = new Int16Array(buf);
          for (let i = 0; i < samples.length; i++) {
            if (Math.abs(samples[i]) > 400) { hasHeardAudioRef.current = true; break; }
          }
        }

        const currentWs = wsRef.current;
        if (currentWs?.readyState === WebSocket.OPEN) {
          currentWs.send(buf);
        } else if (currentWs?.readyState === WebSocket.CONNECTING) {
          dgPendingRef.current.push(buf);
        }
        // Fix: drop buffer if ws is closing/closed — prevents memory buildup
      };

      addLog("🎙️ Listening to system audio...");
      return true;
    } catch (err) {
      isRecordingRef.current = false;
      const safeErr = err instanceof Error ? sanitizeText(err.message) : "Unknown error";
      addLog(`[ERROR] ${safeErr}`);
      console.error("[CloakIQ audio] could not start listening:", err);
      if (isMountedRef.current) setIsRecording(false);
      performCleanup();
      return false;
    }
  };

  const stopInterview = () => {
    isRecordingRef.current = false;
    if (isMountedRef.current) {
      setIsRecording(false);
      setLiveText("");
      setLiveFinal("");
      setLivePartial("");
      setStatusWarning("");
      setEndOfSpeech(0);
      setSpeechStarted(0);
      setReconnecting(false);
    }
    dgAccumulatedRef.current = "";
    dgPartialRef.current = "";
    resetMeta();
    finalizeWaiterRef.current = null;
    addLog("Stopped.");
    performCleanup();
  };

  const clearMessages = useCallback(() => { setMessages([]); setLiveText(""); }, []);

  // The language was switched during a call: close the socket and open a
  // new one with the new language. Audio keeps flowing — chunks sent while the
  // new socket is connecting are buffered — and nothing already transcribed is
  // lost, because this is not a dropped connection.
  const previousLanguageRef = useRef(deepgramLanguage);
  useEffect(() => {
    if (previousLanguageRef.current === deepgramLanguage) return;
    previousLanguageRef.current = deepgramLanguage;
    if (!isRecordingRef.current || !isMountedRef.current) return;
    addLog(`Language changed to ${deepgramLanguage || "English"} — reopening the transcription stream`);
    const ws = wsRef.current;
    if (ws) {
      closingRef.current = true;
      ws.onmessage = null;
      ws.onerror = null;
      ws.onclose = null;
      try { ws.close(); } catch { /* already closed */ }
      wsRef.current = null;
      closingRef.current = false;
    }
    stopKeepalive();
    if (reconnectTimerRef.current) {
      clearTimeout(reconnectTimerRef.current);
      reconnectTimerRef.current = null;
    }
    reconnectAttemptsRef.current = 0;
    setReconnecting(false);
    connectRef.current?.();
  }, [deepgramLanguage, addLog]);
  // The transcript belongs to the session, not to one run of live
  // mode: stopping and starting again keeps it, a new session starts empty.
  const clearTranscript = useCallback(() => { setTranscript([]); }, []);
  const clearLogs = useCallback(() => setLogs([]), []);
  const clearLiveText = useCallback(() => {
    setLiveText("");
    setLiveFinal("");
    setLivePartial("");
    dgAccumulatedRef.current = "";
    dgPartialRef.current = "";
    resetMeta();
  }, [resetMeta]);

  // Asks the engine to finalise what it has heard so far, so the last
  // words before a manual send are included. Resolves with the text to send as
  // soon as the final result arrives, or after 500 ms at the latest — and in
  // that case with the words on screen (final plus interim), which is what the
  // user saw when they pressed the key. A KeepAlive right after the Finalize
  // keeps the stream open afterwards.
  const finalize = useCallback(async (): Promise<string> => {
    const visible = () => {
      const acc = dgAccumulatedRef.current;
      const partial = dgPartialRef.current;
      return partial ? `${acc}${acc ? " " : ""}${partial}` : acc;
    };
    const ws = wsRef.current;
    if (!ws || ws.readyState !== WebSocket.OPEN) return visible();
    return new Promise<string>((resolve) => {
      let settled = false;
      const done = (finalized: boolean) => {
        if (settled) return;
        settled = true;
        finalizeWaiterRef.current = null;
        clearTimeout(timer);
        resolve(finalized ? dgAccumulatedRef.current : visible());
      };
      const timer = setTimeout(() => done(false), 500);
      finalizeWaiterRef.current = () => done(true);
      try {
        ws.send(JSON.stringify({ type: "Finalize" }));
        ws.send(JSON.stringify({ type: "KeepAlive" }));
      } catch {
        done(false);
      }
    });
  }, []);

  return {
    messages,
    transcript,
    liveText,
    liveFinal,
    livePartial,
    reconnecting,
    isRecording,
    logs,
    isModelReady,
    downloadProgress,
    statusWarning,
    endOfSpeech,
    speechStarted,
    speechMeta,
    startInterview,
    stopInterview,
    finalize,
    clearMessages,
    clearTranscript,
    clearLogs,
    clearLiveText,
    addLog,
  };
}
