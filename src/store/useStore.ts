import { create } from "zustand";
import type { ProviderName } from "../lib/ai";

/** How long each step of one answer took (see lib/latency.ts). */
export interface LatencyRecord {
  id: string;
  kind: "live" | "screen" | "follow-up" | "chat";
  /** When the question was detected (live: the engine's end-of-speech; screen: the capture; chat/follow-up: the send). */
  detectedAt: number;
  /** When the request was handed to the provider. */
  requestAt: number;
  /** When the first token reached the screen; null when no token ever arrived. */
  firstTokenAt: number | null;
  doneAt: number | null;
  provider: string;
  model: string;
  /** A different provider than the chosen one answered. */
  fallback: boolean;
  /** "ok", or why it switched: "quota" | "error" | "vision" | "hedge" | "failed". */
  reason: string;
  /** A second, parallel request was started because the first was slow. */
  hedged: boolean;
  // Derived, filled by finalizeLatency().
  firstTokenMs: number | null;
  totalMs: number | null;
  detectToRequestMs: number;
}

/** One finalised stretch of what the interviewer said. */
export interface TranscriptSegment {
  at: number;
  text: string;
}

export type AnswerVote = "up" | "down";

/** The state of the AI notes for the call that just ended. */
export type NotesStatus = "idle" | "generating" | "ready" | "error" | "skipped";

export interface NotesState {
  status: NotesStatus;
  text: string;
  error: string;
  /** The transcript the notes were (or are being) written from. */
  transcript: TranscriptSegment[];
  /** Which template the notes use. */
  mode: "interview" | "call";
  /** Session start time of the history entry the notes belong to, when there is one. */
  timestamp: number | null;
}

export const EMPTY_NOTES: NotesState = { status: "idle", text: "", error: "", transcript: [], mode: "interview", timestamp: null };

/** The four answer text sizes. */
export type AnswerFontSize = 12 | 16 | 20 | 24;
export const ANSWER_FONT_SIZES: AnswerFontSize[] = [12, 16, 20, 24];

export interface QAPair {
  /** The answer page this exchange came from (absent on older saved sessions). */
  id?: string;
  question: string;
  answer: string;
  feature: "ai-answer" | "screen" | "chat" | "follow-up";
  timestamp: number;
  latency?: LatencyRecord;
  /** The user's own verdict on this answer; never leaves the machine. */
  vote?: AnswerVote;
  /** Marked as important in the answer picker. */
  marked?: boolean;
}

export interface Solution {
  id: string;
  timestamp: number;
  screenshotBase64?: string;
  solution: string;
  provider: ProviderName;
  model: string;
  interviewType: string;
  /** Whether the session was a job interview or a regular call. */
  mode?: "interview" | "call";
  // No longer populated from a "Code Language" setting (removed — it forced
  // every user, technical or not, through a programming-language picker).
  // Left optional for backward compatibility with older saved history entries.
  language?: string;
  // Rich session data
  companyName?: string;
  position?: string;
  durationSeconds?: number;
  featuresUsed?: ("ai-answer" | "screen" | "chat")[];
  qaHistory?: QAPair[];
  /** What the interviewer said, for the transcript export. */
  transcript?: TranscriptSegment[];
  /** AI notes written after the call. */
  notes?: string;
}

export interface SessionMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  screenshotBase64?: string;
}

export interface CandidateProfile {
  fullName: string;
  email: string;
  phone: string;
  location: string;
  summary: string;
  skills: string;          // comma separated
  experience: string;      // free text: role, company, years
  projects: string;        // free text
  education: string;       // degree, college, year
  certifications: string;
  linkedin: string;
  github: string;
}

export interface InterviewSession {
  /** A job interview (default) or a regular call. */
  mode?: "interview" | "call";
  companyName: string;
  position: string;
  language: string;
  description: string;
  profile: CandidateProfile | null;
}

export interface Settings {
  activeProvider: ProviderName;
  activeModel: string;
  apiKeys: Record<string, string>;
  // Providers the user switched off (double-click on "Active" in Settings).
  // Their key stays saved but they're never used — see lib/providerState.ts.
  disabledProviders?: string[];
  deepgramApiKey: string;
  // Optional Deepgram `language` query param override — left blank by default
  // (Deepgram's own default, English). Power users on a Deepgram plan that
  // supports it can type "multi" here for code-switched Hindi/English
  // ("Hinglish") interviews, or any other Deepgram language code, without
  // changing the default behavior for everyone else.
  deepgramLanguage?: string;
  customInstructions?: string;
  // When the active provider hits a real rate-limit/quota (429) — not any
  // other kind of error — automatically retry the same answer with the next
  // provider the user has already configured a key for. Defaults on since
  // this exists specifically to stop quota errors from blocking an answer;
  // can be turned off in Settings to always stick to the chosen provider.
  autoSwitchProvider?: boolean;
  micDeviceId?: string;
  transcriptionEngine: "deepgram" | "tinyasr";
  // The TinyASR session language (its own code, blank = English) —
  // separate from deepgramLanguage because the two engines name
  // languages differently ("multi" is Deepgram-only).
  tinyasrLanguage?: string;
  opacity?: number;
  autoAI?: boolean;
  autoScroll?: boolean;
  // Move to a new automatic answer when the user is on the newest page and
  // has not touched anything for two seconds. Off = the old behaviour (the
  // answer waits behind the "N new" badge until Ctrl+N).
  autoJumpAnswers?: boolean;
  // Start a second request when the first has shown nothing after three
  // seconds, and keep whichever answers first. Live and screen answers only.
  hedgeAnswers?: boolean;
  // Capture at 16 kHz in 10 ms frames (the rate the speech model expects)
  // instead of the context rate in 100 ms frames. Falls back automatically if
  // the browser refuses a 16 kHz context.
  audio16k?: boolean;
  // Measured time to first token in ms per model, keyed "provider:model"
  // (see lib/ai/speed.ts). Filled in when a key is tested.
  modelSpeed?: Record<string, number>;
  // When each "provider:model" was last measured (epoch ms). A measurement
  // without a time is not recent enough to choose a model from — see
  // freshSpeed in lib/ai/speed.ts.
  modelSpeedAt?: Record<string, number>;
  // Providers whose model the user picked by hand. The "fastest good"
  // default only applies to the others.
  modelChosen?: Record<string, boolean>;
  // Answer text size in pixels (12, 16, 20 or 24). Default 16.
  answerFontSize?: AnswerFontSize;
  // Start listening as soon as a meeting is detected, without the prompt.
  autoStartMeetings?: boolean;
  // Keep a local log of what the question detector decided during live mode
  // (see lib/detectorLog.ts). Off by default; never leaves the machine.
  detectorLog?: boolean;
}

interface CloakStore {
  appScreen: "home" | "interview-setup" | "api-setup" | "audio-setup" | "interview";
  interviewSession: InterviewSession | null;
  savedProfile: CandidateProfile | null;
  isStreaming: boolean;
  error: string | null;
  sessionMessages: SessionMessage[];
  history: Solution[];
  settings: Settings;
  mouseEnabled: boolean;
  /** How many answers of the current session were voted up and down. */
  voteCount: { up: number; down: number };
  /** The AI notes for the call that just ended. */
  notes: NotesState;
  /** The meeting app the main process just noticed (null when none is pending). */
  meeting: { app: string; id: string } | null;
  /** The meeting app that just ended, while the offer to stop is open. */
  meetingEnded: { app: string; id: string } | null;
  /** The main process has warmed the screen source, so listening may start on its own. */
  audioReady: boolean;
  /** Listening was asked for (from the prompt or the always-start setting) and is waiting to start. */
  autoStartLive: boolean;
  /** The offer to stop was accepted; the interview screen ends the call. */
  endCallRequested: boolean;
  /** Whether the interview screen is currently listening. */
  isLive: boolean;

  setAppScreen: (screen: "home" | "interview-setup" | "api-setup" | "audio-setup" | "interview") => void;
  setInterviewSession: (session: InterviewSession) => void;
  clearInterviewSession: () => void;
  setSavedProfile: (profile: CandidateProfile) => void;
  setIsStreaming: (v: boolean) => void;
  setError: (err: string | null) => void;
  /** Clears the AI conversation context and any error — the start of a new session. */
  resetSession: () => void;
  setMouseEnabled: (v: boolean) => void;
  addSessionMessage: (msg: SessionMessage) => void;
  addToHistory: (s: Solution) => void;
  removeFromHistory: (id: string) => void;
  clearHistory: () => void;
  setHistory: (history: Solution[]) => void;
  updateSettings: (partial: Partial<Settings>) => void;
  setApiKey: (provider: string, key: string) => void;
  setSettings: (settings: Settings) => void;
  setVoteCount: (count: { up: number; down: number }) => void;
  setNotes: (patch: Partial<NotesState>) => void;
  setMeeting: (meeting: { app: string; id: string } | null) => void;
  setMeetingEnded: (meeting: { app: string; id: string } | null) => void;
  setAudioReady: (ready: boolean) => void;
  setAutoStartLive: (pending: boolean) => void;
  setEndCallRequested: (requested: boolean) => void;
  setIsLive: (live: boolean) => void;
}

const ENV = {
  groq:        import.meta.env.VITE_GROQ_API_KEY        || "",
  gemini:      import.meta.env.VITE_GEMINI_API_KEY       || "",
  deepgram:    import.meta.env.VITE_DEEPGRAM_API_KEY     || "",
  openrouter:  import.meta.env.VITE_OPENROUTER_API_KEY   || "",
};

export const useStore = create<CloakStore>((set) => ({
  appScreen: "home",
  interviewSession: null,
  savedProfile: null,
  isStreaming: false,
  error: null,
  sessionMessages: [],
  history: [],
  mouseEnabled: false,
  settings: {
    activeProvider: "groq",
    // llama-3.3-70b-versatile shuts down 08/16/26 (Groq's deprecation schedule)
    activeModel: "openai/gpt-oss-120b",
    apiKeys: {
      groq: ENV.groq,
      gemini: ENV.gemini,
      openrouter: ENV.openrouter,
      nvidia: "",
    },
    disabledProviders: [],
    deepgramApiKey: ENV.deepgram,
    customInstructions: "",
    autoSwitchProvider: true,
    micDeviceId: "default",
    transcriptionEngine: "deepgram",
    tinyasrLanguage: "",
    opacity: 1,
    autoAI: true,
    autoScroll: true,
    autoJumpAnswers: true,
    hedgeAnswers: true,
    audio16k: true,
    modelSpeed: {},
    modelSpeedAt: {},
    answerFontSize: 16,
    autoStartMeetings: false,
  },
  voteCount: { up: 0, down: 0 },
  notes: EMPTY_NOTES,
  meeting: null,
  meetingEnded: null,
  audioReady: false,
  autoStartLive: false,
  endCallRequested: false,
  isLive: false,

  setAppScreen: (appScreen) => set({ appScreen }),
  setInterviewSession: (session) => set({ interviewSession: session }),
  clearInterviewSession: () => set({ interviewSession: null }),
  setSavedProfile: (profile) => set({ savedProfile: profile }),
  setIsStreaming: (v) => set({ isStreaming: v }),
  setError: (err) => set({ error: err }),
  resetSession: () => set({ error: null, sessionMessages: [] }),
  setMouseEnabled: (v) => set({ mouseEnabled: v }),
  addSessionMessage: (msg) => set((state) => ({ sessionMessages: [...state.sessionMessages, msg] })),
  addToHistory: (s) => set((state) => ({ history: [s, ...state.history].slice(0, 30) })),
  removeFromHistory: (id) => set((state) => ({ history: state.history.filter((s) => s.id !== id) })),
  clearHistory: () => set({ history: [] }),
  setHistory: (history) => set({ history }),
  updateSettings: (partial) => set((s) => ({ settings: { ...s.settings, ...partial } })),
  setApiKey: (provider, key) => set((s) => ({
    settings: { ...s.settings, apiKeys: { ...s.settings.apiKeys, [provider]: key } },
  })),
  setSettings: (settings) => set({ settings }),
  setVoteCount: (voteCount) => set({ voteCount }),
  setNotes: (patch) => set((s) => ({ notes: { ...s.notes, ...patch } })),
  setMeeting: (meeting) => set({ meeting }),
  setMeetingEnded: (meetingEnded) => set({ meetingEnded }),
  setAudioReady: (audioReady) => set({ audioReady }),
  setAutoStartLive: (autoStartLive) => set({ autoStartLive }),
  setEndCallRequested: (endCallRequested) => set({ endCallRequested }),
  setIsLive: (isLive) => set({ isLive }),
}));
