// Local, zero-cost question detector.
//
// Decides whether what the interviewer just said is worth spending a model
// call on. Live speech-to-text has no reliable punctuation and plenty of small
// talk, so the detector looks at the text in layers:
//
//   1. the whole utterance is split into sentences, and each sentence into
//      clauses (a comma, a dash, or "and / but / so / then …" starts a new
//      one), because a question is often the second or third sentence;
//   2. every clause is scored on its own — small talk and fillers score zero,
//      an explicit question mark or tag question scores highest, then
//      WH-inversion ("what is", "why did", "what experience do you have"),
//      yes/no inversion ("do you", "is there", "can I"), interview prompts
//      ("tell me about", "walk me through"), coding tasks ("write a function",
//      "given a sorted array"), Hinglish openers and other languages;
//   3. the best clause wins, and the answer threshold depends on the context:
//      right after an answer a short follow-up ("your notice period") counts,
//      on its own it does not.
//
// It also reports whether the text reads as a *finished* question, so the
// caller can answer sooner when it clearly is and wait when it is a fragment.
//
//   detectQuestion(text, context?) -> { isQuestion, confidence, reason, complete }
//
// The manual Send shortcut (Ctrl+0) always asks, whatever this returns.

export type QuestionReason =
  | "empty"
  | "filler"
  | "small-talk"
  | "too-short"
  | "statement"
  | "mentions-question"
  | "question-mark"
  | "opener"
  | "opener+question-mark"
  | "wh-inversion"
  | "wh-subject"
  | "wh-pattern"
  | "yes-no"
  | "task"
  | "task+question-mark"
  | "phrase"
  | "short-question"
  | "hinglish"
  | "other-language"
  | "topic";

export interface QuestionVerdict {
  isQuestion: boolean;
  /** 0..1 — how sure the detector is. Only used for display and tuning. */
  confidence: number;
  /** A short machine-readable reason, handy in tests and the diagnostics log. */
  reason: QuestionReason;
  /** True when the text reads as a finished question rather than a fragment. */
  complete: boolean;
}

export interface QuestionContext {
  /** The previous turn produced an answer, so this is most likely a follow-up. */
  afterAnswer?: boolean;
  /** The call has only just started, when nearly everything is small talk. */
  earlyInCall?: boolean;
  /** Average speech-to-text confidence of the words, 0..1. */
  confidence?: number;
}

/** A clause at or above this score is a question on its own. */
const THRESHOLD = 0.7;
/** Right after an answer, a short follow-up only has to reach this. */
const FOLLOW_UP_THRESHOLD = 0.55;
/** In the first seconds of a call, and on poorly recognised speech, only a
 *  clear question counts. */
const STRICT_THRESHOLD = 0.85;
/** Below this speech-to-text confidence the words themselves are in doubt. */
const LOW_CONFIDENCE = 0.55;

// ── Word classes ────────────────────────────────────────────────────────────

// Auxiliaries and modals, including the contracted negatives a live
// transcript produces ("isnt", "dont", "cant").
const AUX = new Set([
  "is", "are", "was", "were", "am", "be", "been", "do", "does", "did", "have", "has", "had",
  "can", "could", "would", "will", "should", "shall", "may", "might", "must", "ought",
  "isnt", "arent", "wasnt", "werent", "dont", "doesnt", "didnt", "cant", "couldnt", "wouldnt",
  "wont", "shouldnt", "hasnt", "havent", "hadnt", "mustnt", "aint", "shant",
]);

// Words that can be the subject after an inverted auxiliary: "do you", "is
// there", "is the", "can anyone", "are both".
const SUBJECT = new Set([
  "you", "i", "we", "they", "he", "she", "it", "this", "that", "there", "the", "a", "an",
  "your", "my", "our", "their", "his", "her", "its", "these", "those", "yours", "mine",
  "ours", "theirs", "anyone", "anybody", "everyone", "everybody", "someone", "somebody",
  "nobody", "people", "teams", "things", "everything", "anything", "something", "nothing",
  "one", "ones", "each", "both", "all", "most", "many", "some", "any", "every",
]);

// The narrower set that blocks inversion: if one of these sits between the
// WH-word and the auxiliary, the clause is an embedded question, not a
// question ("how it was designed", "what the team has done").
const BLOCKING_SUBJECT = new Set([
  "you", "i", "we", "they", "he", "she", "it", "this", "that", "these", "those", "there",
  "the", "a", "an", "my", "your", "our", "their", "his", "her", "its", "people", "teams",
  "everyone", "everybody", "someone", "somebody", "anyone", "anybody", "nobody",
  "everything", "something", "anything", "nothing", "one", "ones",
  "users", "customers", "clients", "management", "engineering", "production", "leadership",
  "engineers", "developers", "designers", "managers", "company", "business", "interviewer",
  "candidate", "candidates", "employees", "staff", "students", "folks", "others", "members",
]);

const WH_WORDS = new Set([
  "what", "why", "how", "when", "where", "which", "who", "whose", "whom",
  "whats", "whos", "wheres", "whens", "whys", "hows",
]);

// Two-word starts that make a WH-clause a question without inversion.
const WH_PATTERNS = new Set([
  "how to", "how come", "how about", "how many", "how much", "how long", "how often",
  "how far", "how fast", "how big", "how old", "how deep", "how soon", "how likely",
  "how so", "how else", "how exactly",
  "what about", "what if", "what else", "what next", "what now", "what happens",
  "what makes", "what kind", "what type", "what sort", "what time", "what for",
  "why not", "why though", "why else",
  "who else", "who all", "where else", "when exactly", "which one", "which ones",
]);

// Whole two- and three-word utterances that are questions on their own.
const SHORT_QUESTIONS = new Set([
  "why not", "how so", "what else", "why though", "how come", "what now", "then what",
  "so what", "what next", "why so", "what happened", "what changed", "what broke",
  "who called", "who said that", "any questions", "any other questions", "anything else",
  "tell me more", "an example", "give an example", "like what",
  "describe yourself", "explain yourself", "introduce yourself",
]);

// Openers that introduce a real question or an interview prompt even without
// any punctuation. Multi-word entries are matched against the start of the
// clause, single words against the first word.
const PROMPT_OPENERS = [
  "tell me", "tell us", "tell me about", "tell us about", "tell me something", "tell me more",
  "tell me everything", "describe", "describe to me", "describe yourself", "explain",
  "explain to me", "explain how", "explain why", "explain what", "explain yourself",
  "walk me through", "take me through", "talk me through", "walk us through", "walk through",
  "talk to me about", "talk to us about", "talk about", "speak about", "speak to",
  "share with", "share your", "share a", "share an", "share one", "share some", "share it",
  "share this", "share that", "give me", "give us", "give an example", "give a", "give some",
  "give your", "show me", "show us", "show how", "teach me", "help me", "take me", "walk me",
  "talk me", "name", "state", "give", "share", "mention", "discuss", "summarize", "summarise",
  "outline", "illustrate", "demonstrate", "introduce yourself", "rate your", "rate the",
  "score your",
  "can you", "could you", "would you", "will you", "have you", "do you", "did you", "are you",
  "were you", "is it", "is there", "are there", "is this", "do we", "have we", "should i",
  "should we", "lets talk", "let's talk", "let's discuss", "lets discuss", "let's go through",
  "lets go through", "let's start with", "lets start with", "let's move on to", "lets move on to",
  "let's look at", "lets look at", "let's dive into", "lets dive into", "let's begin with",
  "lets begin with", "go over", "go through", "go ahead and", "elaborate", "expand on",
  "clarify", "start with", "please tell", "please describe", "please explain", "please share",
  "please give", "please walk", "please talk", "please start", "please go ahead",
  "please elaborate", "please clarify", "please discuss",
  "i want you to", "i'd like you to", "id like you to", "i would like you to",
  "i want to hear", "i'd like to hear", "id like to hear", "i would like to hear",
  "i want to know", "i'd like to know", "id like to know", "i would like to know",
  "i want to understand", "i'd like to understand", "i would like to understand",
  "here's a scenario", "heres a scenario", "here is a scenario", "here's a problem",
  "heres a problem", "here is a problem", "here's a question", "heres a question",
  "here is a question", "here's a situation", "here is a situation", "here's the thing",
  "heres the thing", "here is the thing",
  "consider the following", "consider this scenario", "consider this situation",
  "consider this problem", "consider this example", "consider this case", "consider this code",
  "consider the code", "consider the scenario", "consider the problem",
];

// Interview prompts that are instructions rather than questions ("write a
// function that…", "given a sorted array…"). They deserve an answer just as
// much, so they count — with a lower confidence than an explicit question.
// Entries that are common sentence starters are listed in AMBIGUOUS_TASKS and
// need an object or a coding word before they count.
const TASK_OPENERS = [
  "write", "implement", "solve", "given", "sort", "reverse", "optimize", "optimise", "debug",
  "design", "calculate", "compute", "compare", "difference between", "differences between",
  "pros and cons", "advantages", "disadvantages", "talk about", "suppose", "assume",
  "consider", "imagine", "you are given", "you have a", "you have an", "you have the",
  "you have to", "you have been", "you have two", "you have three", "you have some",
  "you have n", "you have k", "let us say", "let us assume", "let us suppose", "let us consider",
  "let us imagine", "let's say", "let's assume", "let's suppose", "let's consider",
  "let's imagine", "define", "list",
  "refactor", "prove", "derive", "draw", "time complexity", "space complexity", "big o",
  "you need to", "you must", "you should", "your task", "the task is", "the problem is",
  "the goal is", "the challenge is", "a scenario", "the scenario is", "the interviewer",
];

// Task verbs that are also ordinary sentence starters. They only count when
// an object follows ("make a class", "take this array") or a coding word
// appears in the clause ("now reverse the linked list").
const AMBIGUOUS_TASKS = [
  // Temporal adverbs: the next word has to be a verb doing something.
  "now", "then", "first", "next",
  // Verbs that are also ordinary sentence starters: a coding word is needed.
  "make", "take", "pick", "choose", "add", "remove", "test", "review", "handle", "build",
  "create", "list", "find", "define", "start", "consider", "imagine", "suppose", "assume",
  "given", "go", "move", "change", "update", "check", "try", "use", "keep", "run", "read",
  "count", "print", "improve", "reduce", "increase", "maximize", "minimize", "measure",
  "estimate", "predict", "rank", "group", "filter", "fix", "identify", "convert", "merge",
  "split", "parse", "validate",
];

// A verb that is also an ordinary sentence starter only counts as a task when
// a coding or system-design word appears in the clause ("make a class",
// "now reverse the linked list"), so "first let me introduce myself" and
// "take your time" stay statements.

// A coding or system-design word anywhere in the clause makes an ambiguous
// task verb a real task ("now reverse the linked list in place").
const CODING_WORDS = new Set([
  "function", "method", "class", "object", "array", "string", "list", "tree", "graph", "node",
  "hash", "map", "set", "stack", "queue", "heap", "algorithm", "complexity", "code", "program",
  "script", "query", "sql", "database", "table", "index", "api", "endpoint", "request",
  "response", "cache", "thread", "process", "lock", "deadlock", "memory", "pointer", "recursion",
  "loop", "bug", "error", "exception", "binary", "integer", "number", "palindrome", "anagram",
  "substring", "subarray", "matrix", "sorting", "merge", "quicksort", "binary search", "dfs",
  "bfs", "dynamic programming", "dp", "greedy", "system", "architecture", "scalability",
  "scalable", "load balancer", "rate limiter", "shortener", "sharding", "replication",
  "microservice", "microservices", "container", "kubernetes", "docker", "pipeline", "deployment",
  "compiler", "interpreter", "runtime", "garbage", "closure", "promise", "async", "await",
  "callback", "event loop", "concurrency", "parallelism", "mutex", "semaphore", "race",
  "transaction", "isolation", "consistency", "partition", "latency", "throughput", "bottleneck",
  "profiling", "optimization", "refactor", "refactoring", "unit test", "test case", "test cases",
  "linked", "sorted", "unsorted", "duplicates", "duplicate", "anagrams", "substring", "subarray",
  "palindromic", "fibonacci", "factorial", "prime", "primes", "factorial", "leap year",
  "regex", "regular expression", "json", "xml", "csv", "http", "https", "tcp", "udp", "dns",
  "rest", "graphql", "grpc", "websocket", "socket", "kernel", "driver", "firmware", "embedded",
  "circuit", "gate", "flip flop", "register", "cache line", "virtual memory", "paging",
  "segmentation", "scheduler", "preemption", "context switch", "virtualization", "hypervisor",
  "machine learning", "model", "training", "inference", "dataset", "overfitting", "gradient",
  "neural", "transformer", "attention", "embedding", "tokenizer", "vector", "embedding",
  // The nouns a task is usually made of.
  "functions", "methods", "classes", "objects", "arrays", "strings", "lists", "trees", "graphs",
  "nodes", "hashes", "maps", "stacks", "queues", "heaps", "algorithms", "queries", "tables",
  "indexes", "indices", "endpoints", "requests", "responses", "caches", "threads", "processes",
  "locks", "pointers", "loops", "bugs", "errors", "exceptions", "binaries", "integers", "numbers",
  "palindromes", "anagrams", "substrings", "subarrays", "matrices", "duplicates", "primes",
  "tests", "unit tests", "test cases", "linked lists", "linked list", "binary tree",
  "binary trees", "hash map", "hash maps", "hash table", "hash tables", "load balancers",
  "rate limiters", "url shorteners", "design patterns", "microservices", "containers",
  "transactions", "partitions", "latencies", "bottlenecks", "sockets", "kernels", "drivers",
  "circuits", "gates", "registers", "schedulers", "models", "datasets", "embeddings", "vectors",
  "tokens", "element", "elements", "field", "fields", "column", "columns", "row", "rows",
  "character", "characters", "pair", "pairs", "median", "mean", "average", "sum", "product",
  "minimum", "maximum", "max", "min", "frequency", "occurrence", "occurrences", "vowel",
  "vowels", "consonant", "consonants", "word", "words", "sentence", "sentences", "line", "lines",
  "path", "paths", "target", "position", "positions", "length", "size", "capacity", "difference",
  "differences", "intersection", "union", "subset", "subsets", "permutation", "permutations",
  "combination", "combinations", "sequence", "sequences", "series", "pattern", "patterns",
  "missing", "repeated", "common", "unique", "distinct", "largest", "smallest", "highest",
  "lowest", "kth", "nth", "output", "outputs", "input", "inputs", "tradeoffs", "trade-offs",
  "data structure", "data structures", "test", "code", "time complexity", "space complexity",
  "performance", "efficiency", "reliability", "availability", "fault tolerance", "security",
  "authentication", "authorization", "encryption", "hashing", "caching", "indexing",
  "pagination", "logging", "monitoring", "alerting", "tracing", "observability",
  "serialization", "deserialization", "compilation", "deployment", "rollback", "migration",
  "backup", "recovery", "failover", "redundancy", "idempotency", "idempotent", "bandwidth",
  "utilization", "saturation",
  "solution", "solutions", "brute force", "pseudocode", "pseudo code", "logic", "implementation",
  "version", "versions", "variant", "variants", "edge case", "edge cases",
  "email", "address", "addresses", "url", "urls", "password", "username", "date", "dates",
  "timestamp", "timestamps", "id", "ids", "file", "files", "record", "records", "item", "items",
  "user", "users", "order", "orders", "product", "products", "account", "accounts", "message",
  "messages", "event", "events", "job", "jobs", "task", "tasks", "parameter", "parameters",
  "argument", "arguments", "variable", "variables", "property", "properties", "attribute",
  "attributes", "header", "headers", "cookie", "cookies", "log", "logs", "text", "image",
  "images", "video", "form", "forms",
]);

// The multi-word entries of CODING_WORDS, matched as plain substrings.
const CODING_PHRASES = Array.from(CODING_WORDS).filter((w) => w.includes(" "));

// Hindi / Hinglish openers, because code-switched interviews are common.
const HINGLISH_OPENERS = [
  "kya", "kyu", "kyun", "kyon", "kaise", "kaisa", "kaisi", "kab", "kahan", "kaun", "kitna",
  "kitni", "kitne", "batao", "bataiye", "batayein", "bata", "samjhao", "samjhaiye", "samjha",
  "aapne", "aap ka", "aap ki", "aapke", "aapka", "aapki", "tumne", "tumhara", "tumhari",
  "kya aap", "kya tum", "kya hum",
  "describe karo", "explain karo", "explain kar", "batao ki", "bataiye ki", "kaise karenge",
  "kaise karoge", "kya hoga", "kya hai", "kaun sa", "kaun si", "kaunse", "kya karenge",
  "kya karoge", "kya karna", "kaise karte", "kaise hoga", "kab tak", "kaun hai", "kaun hoga",
  "kitna time", "kitne saal", "batao kya", "batao kaise", "bataiye kya", "bataiye kaise",
  "samjhao kaise", "samjhao kya", "explain karo ki", "describe karo ki", "walk through karo",
  "code likho", "likho", "implement karo", "solve karo", "find karo", "batao apna",
  "apna experience", "apne bare mein", "apne aap ko", "khud ko introduce", "introduce yourself",
  "koi question", "koi sawaal", "sawaal hai", "koi doubt", "kuch poochna", "poochna hai",
  "aap kya", "aap kaise", "aap kab", "aap kahan", "aap kaun", "aap kitna", "kya aapne",
  "kya karoge", "kya sochte", "kya lagta", "kaise sochte", "kyun chhodna", "kyun join",
  "kahan se", "kab se", "kitne time", "kitna package", "kitni salary", "notice period kya",
];

// Openers for the other languages the app can transcribe. Ambiguous words
// ("que", "che", "was", "wat", "ne") are only listed inside a phrase.
const OTHER_LANGUAGE_OPENERS: Record<string, string[]> = {
  es: [
    "qué", "que es", "que pasa", "que harías", "que opinas", "que te parece", "que puedes",
    "que has", "que vas", "que mejorarías", "que aprendiste", "que hiciste", "que te motiva",
    "que te gusta", "que no", "que tal", "cuál", "cual es", "cuáles", "quién", "quiénes",
    "dónde", "cuándo", "cómo", "por qué", "por que", "cuánto", "cuánta", "cuántos", "cuántas",
    "puedes", "puede", "podrías", "tienes", "has", "eres", "estás", "hay", "cuéntame", "describe",
    "explica", "habla sobre", "háblame de", "dime", "dame un ejemplo", "vamos a hablar",
    "supón", "imagina", "dado", "escribe", "implementa", "resuelve", "encuentra", "ordena",
    "invierte", "optimiza", "corrige", "diseña", "calcula", "compara", "diferencia entre",
    "ventajas", "desventajas", "pros y contras", "complejidad", "qué tal", "cómo estás",
    "cómo funciona", "cómo harías", "cuál es", "qué opinas", "qué harías", "qué te parece",
    "puedes explicar", "puedes describir", "puedes contarme", "me puedes decir",
    "me puedes contar", "hay alguna", "tienes alguna", "tienes experiencia",
  ],
  fr: [
    "quoi", "quel", "quelle", "quels", "quelles", "qui", "où", "quand", "comment", "pourquoi",
    "combien", "est-ce que", "est-ce qu'il", "est-ce qu'on", "peux-tu", "pouvez-vous", "tu peux",
    "vous pouvez", "as-tu", "avez-vous", "es-tu", "êtes-vous", "y a-t-il", "parle-moi",
    "parlez-moi", "décris", "décrivez", "explique", "expliquez", "raconte", "racontez",
    "dis-moi", "dites-moi", "donne-moi", "donnez-moi", "parle de", "parlez de", "on va parler",
    "suppose", "supposez", "imagine", "imaginez", "écris", "écrivez", "implémente",
    "implémentez", "résous", "résolvez", "trouve", "trouvez", "trie", "triez", "inverse",
    "optimise", "optimisez", "corrige", "corrigez", "conçois", "concevez", "calcule", "comparez",
    "différence entre", "avantages", "inconvénients", "complexité", "qu'est-ce que",
    "qu'est ce que", "est-ce que tu", "est-ce que vous", "comment ça", "comment ça marche",
    "peux-tu expliquer", "pouvez-vous expliquer", "peux-tu décrire", "pouvez-vous décrire",
    "tu as", "vous avez", "tu es", "vous êtes", "y a-t-il", "il y a",
  ],
  de: [
    "warum", "wieso", "weshalb", "wie", "wann", "wo", "wer", "welche", "welcher",
    "welches", "wessen", "wie viel", "wie viele", "kannst du", "können sie", "hast du",
    "haben sie", "bist du", "sind sie", "gibt es", "ist es", "erzähl mir", "erzählen sie",
    "beschreibe", "beschreiben sie", "erkläre", "erklären sie", "nenne", "nennen sie",
    "gib mir", "geben sie", "sprich über", "sprechen wir über", "angenommen", "stell dir vor",
    "schreibe", "implementiere", "löse", "finde", "sortiere", "kehre um", "optimiere", "behebe",
    "entwirf", "berechne", "vergleiche", "unterschied zwischen", "vor- und nachteile",
    "zeitkomplexität", "speicherkomplexität", "was ist", "was sind", "was war", "was waren",
    "was bedeutet", "was machst", "was hast", "was denkst", "was meinst", "wie funktioniert",
    "wie würdest", "wie kannst", "wie hast", "wie ist", "wie sind", "warum hast", "warum ist",
    "warum willst", "kannst du mir", "kannst du erklären", "kannst du beschreiben",
    "erzähl mir von", "erzähl mir etwas", "erkläre mir", "beschreibe mir", "nenne mir",
    "gib mir ein", "gib mir eine", "gib ein", "gib eine",
  ],
  pt: [
    "o que", "qual", "quais", "quem", "onde", "quando", "como", "por que", "por quê", "quanto",
    "quantos", "quantas", "você pode", "pode me", "você tem", "tem alguma", "você é", "há",
    "existe", "me conte", "conte-me", "descreva", "explique", "fale sobre", "me fale",
    "me dê", "dê um exemplo", "vamos falar", "suponha", "imagine", "escreva", "implemente",
    "resolva", "encontre", "ordene", "inverta", "otimize", "corrija", "projete", "calcule",
    "compare", "diferença entre", "vantagens", "desvantagens", "prós e contras", "complexidade",
    "o que é", "o que você", "o que você faria", "como funciona", "como você", "como faria",
    "qual é", "qual foi", "você pode explicar", "você pode descrever", "você tem experiência",
    "me conta", "me conte sobre", "me fala sobre", "me dê um", "me dê uma", "fale sobre",
    "fale um pouco", "conte um pouco", "conte-me sobre", "descreva uma", "explique como",
    "explique por que", "explique o que", "suponha que", "imagine que", "dado um", "dada uma",
  ],
  it: [
    "che cosa", "che ne", "che tipo", "che differenza", "che cosa faresti", "qual", "quali",
    "chi", "dove", "quando", "perché", "quanto", "quanti", "quante", "puoi", "potresti",
    "hai", "sei", "c'è", "ci sono", "raccontami", "descrivi", "spiega", "parlami di", "parla di",
    "dimmi", "dammi un esempio", "parliamo di", "supponiamo", "immagina", "scrivi", "implementa",
    "risolvi", "trova", "ordina", "inverti", "ottimizza", "correggi", "progetta", "calcola",
    "confronta", "differenza tra", "vantaggi", "svantaggi", "complessità", "che cosa è",
    "che cosa faresti", "che cosa ne", "che ne pensi", "che tipo di", "qual è", "quale è",
    "come funziona", "come faresti", "come hai", "come gestisci", "perché hai", "perché vuoi",
    "puoi spiegare", "puoi descrivere", "puoi raccontare", "mi puoi dire", "mi puoi raccontare",
    "hai mai", "hai esperienza", "sei mai", "c'è un", "c'è una", "ci sono", "raccontami un",
    "raccontami una", "descrivimi", "spiegami", "parlami del", "parlami della", "dimmi un",
    "dimmi una", "dammi un", "dammi una", "supponiamo che", "immagina di", "scrivi un",
    "scrivi una", "implementa un", "implementa una", "risolvi il", "risolvi la", "trova il",
    "trova la", "ordina l", "inverti l", "ottimizza il", "ottimizza la", "correggi il",
    "correggi la", "progetta un", "progetta una", "calcola il", "calcola la", "confronta il",
    "confronta la", "differenza tra", "complessità",
  ],
  nl: [
    "wat", "waarom", "hoe", "wanneer", "waar", "wie", "welke", "hoeveel", "kun je", "kunt u",
    "heb je", "hebt u", "ben je", "bent u", "is er", "zijn er", "vertel me", "vertel eens",
    "beschrijf", "leg uit", "leg me uit", "praat over", "geef me", "geef een voorbeeld",
    "laten we praten", "stel dat", "neem aan", "veronderstel", "schrijf", "implementeer",
    "los op", "vind", "sorteer", "keer om", "optimaliseer", "repareer", "ontwerp", "bereken",
    "vergelijk", "verschil tussen", "voor- en nadelen", "complexiteit", "wat is", "wat zijn",
    "wat was", "wat waren", "wat betekent", "wat doe", "wat denk", "wat vind", "hoe werkt",
    "hoe zou", "hoe kan", "hoe heb", "hoe is", "hoe zijn", "waarom heb", "waarom is",
    "waarom wil", "kun je", "kunt u", "kun je mij", "kunt u mij", "kun je uitleggen",
    "kun je beschrijven", "kun je vertellen", "vertel me over", "vertel eens over",
    "leg me uit", "leg uit hoe", "leg uit waarom", "leg uit wat", "beschrijf een",
    "beschrijf je", "geef me een", "geef me een voorbeeld", "geef een voorbeeld van",
    "stel dat je", "neem aan dat", "veronderstel dat", "schrijf een", "schrijf de",
    "implementeer een", "los het", "los de", "vind de", "vind het", "sorteer de", "sorteer het",
    "keer de", "keer het", "optimaliseer de", "optimaliseer het", "repareer de", "repareer het",
    "ontwerp een", "ontwerp de", "bereken de", "bereken het", "vergelijk de", "vergelijk het",
  ],
  ru: [
    "что", "почему", "зачем", "как", "когда", "где", "кто", "какой", "какая", "какие", "чей",
    "сколько", "можешь", "можете", "ты можешь", "вы можете", "у тебя есть", "у вас есть",
    "есть ли", "расскажи", "расскажите", "опиши", "опишите", "объясни", "объясните",
    "расскажи про", "поговорим о", "давай поговорим", "предположим", "представь", "напиши",
    "напишите", "реализуй", "реши", "найди", "отсортируй", "переверни", "оптимизируй",
    "исправь", "спроектируй", "вычисли", "сравни", "разница между", "преимущества",
    "недостатки", "сложность", "что такое", "что это", "что вы", "что ты", "что бы вы",
    "что бы ты", "как работает", "как бы вы", "как бы ты", "как ты", "как вы", "почему вы",
    "почему ты", "почему не", "можешь ли", "можете ли", "можешь рассказать", "можете рассказать",
    "можешь объяснить", "можете объяснить", "можешь описать", "можете описать", "у тебя есть",
    "у вас есть", "есть ли у", "расскажи о", "расскажи про", "расскажи мне", "расскажите о",
    "расскажите про", "расскажите мне", "опиши свой", "опишите свой", "объясни как",
    "объясни почему", "объясни что", "объясните как", "объясните почему", "объясните что",
    "давай поговорим о", "давайте поговорим о", "предположим что", "представь что",
    "представьте что", "напиши функцию", "напишите функцию", "напиши код", "напишите код",
    "реализуй функцию", "реализуйте функцию", "реши задачу", "решите задачу", "найди ошибку",
    "найдите ошибку", "отсортируй массив", "отсортируйте массив", "переверни строку",
    "переверните строку", "оптимизируй код", "оптимизируйте код", "исправь ошибку",
    "исправьте ошибку", "спроектируй систему", "спроектируйте систему", "вычисли сумму",
    "вычислите сумму", "сравни два", "сравните два", "разница между", "преимущества и",
    "недостатки и", "сложность алгоритма", "временная сложность", "пространственная сложность",
  ],
  pl: [
    "co", "dlaczego", "czemu", "jak", "kiedy", "gdzie", "kto", "który", "która", "które", "ile",
    "czy", "czy możesz", "czy masz", "opowiedz", "opisz", "wyjaśnij", "powiedz mi",
    "porozmawiajmy", "załóżmy", "wyobraź sobie", "napisz", "zaimplementuj", "rozwiąż", "znajdź",
    "posortuj", "odwróć", "zoptymalizuj", "napraw", "zaprojektuj", "oblicz", "porównaj",
    "różnica między", "zalety", "wady", "złożoność", "co to jest", "co to", "co myślisz",
    "co sądzisz", "co zrobiłbyś", "co byś zrobił", "co byś zrobiła", "jak działa", "jak byś",
    "jak możesz", "jak masz", "jak wygląda", "dlaczego chcesz", "dlaczego nie", "czy możesz mi",
    "czy możesz opowiedzieć", "czy możesz opisać", "czy możesz wyjaśnić", "czy masz",
    "czy masz doświadczenie", "opowiedz mi o", "opowiedz o", "opisz swoje", "opisz sytuację",
    "wyjaśnij jak", "wyjaśnij dlaczego", "wyjaśnij co", "powiedz mi o", "porozmawiajmy o",
    "załóżmy że", "wyobraź sobie że", "napisz funkcję", "napisz kod", "zaimplementuj funkcję",
    "rozwiąż problem", "znajdź błąd", "posortuj tablicę", "odwróć tablicę", "odwróć string",
    "zoptymalizuj kod", "napraw błąd", "zaprojektuj system", "oblicz sumę", "porównaj dwa",
    "złożoność czasowa", "złożoność pamięciowa",
  ],
  id: [
    "apa", "kenapa", "mengapa", "bagaimana", "kapan", "di mana", "siapa", "yang mana", "berapa",
    "bisa", "bisakah", "apakah", "punya", "ceritakan", "jelaskan", "deskripsikan", "bicarakan",
    "beri contoh", "mari kita bicara", "misalkan", "bayangkan", "tulis", "implementasikan",
    "selesaikan", "cari", "urutkan", "balik", "optimalkan", "perbaiki", "rancang", "hitung",
    "bandingkan", "perbedaan antara", "kelebihan", "kekurangan", "kompleksitas", "apa yang",
    "apa saja", "apa itu", "apa pendapat", "apa alasan", "bagaimana cara", "bagaimana kamu",
    "bagaimana Anda", "bagaimana jika", "kenapa kamu", "kenapa Anda", "mengapa kamu",
    "bisakah kamu", "bisakah Anda", "apakah kamu", "apakah Anda", "apakah ada", "ceritakan tentang",
    "ceritakan pengalaman", "jelaskan bagaimana", "jelaskan mengapa", "jelaskan apa",
    "beri saya contoh", "berikan contoh", "mari kita bicarakan", "misalkan kamu", "bayangkan kamu",
    "tulis fungsi", "tulis sebuah", "implementasikan fungsi", "selesaikan masalah", "cari bug",
    "urutkan array", "balik string", "optimalkan kode", "perbaiki bug", "rancang sistem",
    "hitung jumlah", "bandingkan dua", "kompleksitas waktu", "kompleksitas ruang",
  ],
  vi: [
    "gì", "tại sao", "vì sao", "thế nào", "như thế nào", "khi nào", "ở đâu", "ai", "nào",
    "bao nhiêu", "có thể", "bạn có", "có không", "hãy kể", "kể cho tôi", "mô tả", "giải thích",
    "nói về", "cho tôi một ví dụ", "giả sử", "hãy tưởng tượng", "viết", "triển khai", "giải",
    "tìm", "sắp xếp", "đảo ngược", "tối ưu", "sửa", "thiết kế", "tính", "so sánh",
    "sự khác biệt", "ưu điểm", "nhược điểm", "độ phức tạp", "tại sao bạn", "vì sao bạn",
    "thế nào là", "như thế nào để", "khi nào bạn", "ở đâu bạn", "bạn có thể", "bạn có kinh nghiệm",
    "bạn đã từng", "có gì", "còn gì", "kể cho tôi nghe", "hãy kể về", "mô tả một", "giải thích cách",
    "giải thích tại sao", "giải thích điều", "nói về kinh nghiệm", "cho tôi ví dụ", "giả sử rằng",
    "hãy tưởng tượng rằng", "viết hàm", "viết một hàm", "triển khai một", "giải bài toán",
    "tìm lỗi", "sắp xếp mảng", "đảo ngược chuỗi", "tối ưu hóa mã", "sửa lỗi", "thiết kế hệ thống",
    "tính tổng", "so sánh hai", "độ phức tạp thời gian", "độ phức tạp không gian",
  ],
  ar: [
    "لماذا", "كيف", "متى", "أين", "من", "ما", "ماذا", "أي", "كم", "هل", "هل يمكنك", "هل تستطيع",
    "هل لديك", "أخبرني", "حدثني", "صف", "اشرح", "تحدث عن", "أعطني مثال", "لنفترض", "تخيل",
    "اكتب", "نفذ", "حل", "جد", "رتب", "اعكس", "حسن", "أصلح", "صمم", "احسب", "قارن",
    "الفرق بين", "مزايا", "عيوب", "تعقيد", "ما هو", "ما هي", "ما رأيك", "ما الذي", "ماذا تفعل",
    "ماذا ستفعل", "كيف يعمل", "كيف تفعل", "كيف تتعامل", "لماذا تريد", "لماذا تركت", "لماذا اخترت",
    "هل يمكنك أن", "هل تستطيع أن", "هل لديك خبرة", "هل سبق لك", "أخبرني عن", "حدثني عن",
    "صف لي", "اشرح لي", "اشرح كيف", "اشرح لماذا", "تحدث عن خبرتك", "أعطني مثالا", "أعطني مثالاً",
    "لنفترض أن", "تخيل أن", "اكتب دالة", "اكتب برنامج", "نفذ دالة", "حل المشكلة", "جد الخطأ",
    "رتب المصفوفة", "اعكس السلسلة", "حسن الكود", "أصلح الخطأ", "صمم نظام", "احسب المجموع",
    "قارن بين", "التعقيد الزمني", "التعقيد المكاني",
  ],
};

// Languages that do not put the question word first: Turkish puts it in the
// middle, and Chinese, Japanese and Korean mark a question with a particle
// at the end or an interrogative anywhere in the sentence.
const TURKISH_ANYWHERE = [
  "neden", "niye", "nasıl", "ne zaman", "nerede", "kim", "hangi", "kaç", "var mı",
  "ne kadar", "ne gibi", "ne yaptın", "ne yapar", "ne düşünüyorsun", "ne oldu", "ne olur",
  "kaç tane", "kimdir", "nedir", "anlat", "açıkla", "örnek ver", "anlatır mısın",
  "açıklar mısın", "söyleyebilir misin", "biliyor musun", "musun", "misin", "mısın",
].map((w) => new RegExp(`(^|\\s)${w}(\\s|$)`));

// Interrogatives: a question wherever they appear.
const CJK_QUESTION_WORDS = [
  /为什么|怎么|如何|什么时候|哪里|哪儿|谁|哪个|哪些|多少|多久|多大|几个|是不是|能不能|可以吗|什么/,
  /なぜ|どうして|どう|いつ|どこ|誰|だれ|どの|どれ|いくつ|いくら|何で|何が|何を|何の|何です/,
  /왜|어떻게|언제|어디|누가|누구|어떤|몇/,
];

// Particles that turn the sentence they end into a question.
const CJK_QUESTION_ENDINGS = /(吗|呢|ですか|ますか|のか|인가요|인가|까요|나요|습니까|건가요|한가요|되나요|있나요|있습니까|할까요|일까요)$/;

// Prompts and tasks in those languages.
const CJK_PROMPTS = /書いて|実装して|解いて|見つけて|ソート|逆順|最適化|修正して|設計して|計算して|比較して|違い|利点|欠点|計算量|教えて|説明して|話して|聞かせて|例を挙げ|告诉我|讲讲|说说|介绍一下|举个例子|写一个|알려주|설명해|말해|예를 들어|작성해|구현해|풀어|찾아|정렬|역순|최적화|수정해|설계해|계산해|비교해|차이|장점|단점|복잡도/;

// Phrases that are questions wherever they appear, even with no punctuation.
const QUESTION_PHRASES = [
  /\bany questions\b/,
  /\bany other questions\b/,
  /\bquestions? for (?:me|us)\b/,
  /\banything you (?:want|would like|like) to ask\b/,
  /\banything you (?:want|would like|like) to know\b/,
  /\bwhat questions\b/,
  /\bdo you have (?:any )?questions\b/,
  /\bdo you want to ask anything\b/,
  /\bis there anything you (?:want|would like) to ask\b/,
  /\bwhat would you like to ask\b/,
  /\bany doubts\b/,
  /\bany queries\b/,
  /\bkoi (?:question|sawaal|doubt)\b/,
  /\bsawaal hai\b/,
  /\banything else (?:you|we) (?:want|would like|like|need) to (?:add|ask|say|share|mention|know)\b/,
  /\banything else (?:to add|to ask|to say|to share|to mention)\b/,
];

// Whole utterances that are acknowledgements, not questions.
const FILLERS = [
  "ok", "okay", "right", "yeah", "yes", "yep", "yup", "sure", "thanks", "thank you", "thats all",
  "that's all", "got it", "hmm", "hm", "mm", "mhm", "alright", "all right", "cool", "nice",
  "great", "perfect", "i see", "makes sense", "no", "nope", "nah", "fine", "good", "okay good",
  "okay thanks", "right right", "yeah yeah", "sounds good", "understood", "noted",
  "okay right", "right okay", "yeah okay", "okay yeah", "yeah right", "right yeah",
  "acha", "achha", "accha", "theek hai", "thik hai", "theek", "haan", "ha", "ji", "sahi hai",
  "bilkul", "ok ji", "okay ji", "shukriya", "dhanyavaad", "bahut badhiya", "badhiya",
  "thanks a lot", "thank you so much", "okay great", "great thanks", "good good", "very good",
  "ok thanks", "all good", "no problem", "no worries", "you too", "same here", "likewise",
  "i agree", "i understand", "fair enough", "true", "exactly", "indeed", "correct",
  "thats right", "that's right", "thats correct", "that's correct", "good to know",
];

// Conversational lead-ins that carry no meaning ("so what makes you…",
// "okay so how would you…"). Stripped before the opener check so the real
// opener is seen.
const LEAD_INS = [
  "okay so", "ok so", "alright so", "right so", "yeah so", "so basically", "so like",
  "so yeah", "okay yeah", "yeah okay", "okay right", "right okay", "okay then", "so then",
  "and then", "and so", "but so", "and now", "okay now", "so now", "all right so",
  "okay", "ok", "yeah", "yes", "right", "alright", "cool", "thanks", "thank you", "sorry",
  "so", "well", "and", "but", "also", "then", "basically", "actually", "honestly", "please",
  "um", "uh", "hmm", "like", "now then", "just", "now", "to", "you know", "i mean", "lets see",
  "let's see", "let me see", "anyway", "anyways", "so anyway", "okay anyway",
];

// Greetings, audio and screen checks, and meeting logistics. They are asked
// as questions but need no answer.
const SMALL_TALK = [
  "hi", "hello", "hey", "hi there", "hello there", "good morning", "good afternoon",
  "good evening", "good night", "namaste", "namaskar", "salaam", "salam",
  "how are you", "how are you doing", "how are you today", "how is it going", "how's it going",
  "how are things", "how is everything", "how's everything", "how is your day", "how's your day",
  "how has your day been", "how was your weekend", "how is the weather", "how's the weather",
  "how is life", "how's life", "how is it going so far", "how's it going so far",
  "what's up", "whats up", "what is up", "what's new", "whats new", "how have you been",
  "nice to meet you", "nice to meet you too", "pleasure to meet you", "good to meet you",
  "good to see you", "good to see you again", "thanks for joining", "thank you for joining",
  "thanks for coming", "thank you for coming", "thanks for your time", "welcome", "welcome aboard",
  
  "can you hear me", "can you hear me now", "can you hear me okay", "can you hear me fine",
  "do you hear me", "can you hear us", "are you there", "are you here", "are we connected",
  "am i audible", "am i visible", "is my audio okay", "is my audio fine", "is my audio clear",
  "is my mic working", "is my microphone working", "is my connection okay", "is my connection fine",
  "is my video okay", "is my video fine", "is my screen visible", "is my screen shared",
  "can you see me", "can you see my screen", "can you see the screen",
  "do you see my screen",
  "did you get that", "are you with me",
  "are you following", "do you follow", "do you understand", "is this working", "is it working",
  "is that working", "is everything okay", "is everything fine", "is everything good",
  "is that okay", "is that all",
  "is that it", "is all good", "is all okay", "does that make sense", "does that sound good",
  "does that sound okay", "does that look good", "does that look okay", "got it",
  "let me share my screen", "i'm going to share my screen", "i am sharing my screen",
  "i'll share my screen", "i am going to share my screen", "let me pull up", "let me open",
  "let me find", "let me check", "let me look", "let me bring up", "let me start the recording",
  "i'm going to record", "i am recording", "i'm recording",
  "give me a second", "give me a moment", "give me a minute", "one second", "one moment",
  "just a second", "just a moment", "hold on", "hang on", "wait a moment", "wait a second",
  "sorry about that", "sorry for the delay", "sorry for the wait", "apologies", "excuse me",
  
  "start whenever you're ready", "start when you're ready", "ready when you are",
  
  "are we ready", "are we good", "are we set", "can we start",
  "can we begin", "shall we start", "shall we begin", "should we start", "do we start",
  "let me introduce myself", "i'll introduce myself", "i am going to introduce myself",
  "let me tell you about", "i'll tell you about", "i want to tell you about",
  "let me explain", "let me give you some background", "let me give you some context",
  "before we start", "before we begin", "let's get started", "lets get started",
  "we can start", "we can begin", "i'll start with", "i'll begin with",
  "can you repeat that", "could you repeat that", "can you say that again",
  "could you say that again", "say that again", "please repeat", "can you repeat",
  "could you repeat", "speak a bit louder", "speak louder",
  "a bit louder",
  
  
  
  "have a seat", "have a good",
  "have a nice", "have a great", "have a wonderful",
  "have fun", "have a break", "have a rest", "have a glass", "have a cup",
  "i'm back", "i am back", "we lost you", "you were muted", "you are muted", "you're on mute",
  "you're muted", "i couldn't hear you", "i could not hear you", "i didn't catch that",
  "i did not catch that", "your audio is breaking up", "you're breaking up", "youre breaking up",
  "i think you are muted", "i think you're muted",
  // Meeting logistics that start like a task.
  "use your camera", "use your mic", "use your microphone", "use headphones", "use a headset",
  "keep your camera", "keep your mic", "keep yourself", "keep it up", "put your camera",
  "put your mic", "put the mic", "put the camera", "put the call", "put the meeting",
  "put the screen", "put the window", "put the code", "put the link", "put the file",
  "put the document", "put the problem", "put the question", "put the answer", "put the resume",
  "put the notes", "put the transcript", "turn your camera", "turn your mic", "turn on your",
  "turn off your", "set your camera", "set your mic", "get your camera", "move your camera",
  "change your camera", "check your mic", "check your audio", "check your camera",
  "check your connection", "check your internet", "check your network", "check your sound",
  "mute yourself", "unmute yourself", "mute your mic", "unmute your mic",
  "start the program", "start the meeting", "start the call", "start the recording",
  "start the session", "start the interview", "start the screen share",
  "start the timer", "start the clock", "stop the recording", "stop the meeting", "stop the call",
  "stop the screen share", "join the meeting", "join the call", "leave the meeting",
  "end the meeting", "end the call", "open the link", "open the file", "open the document",
  "click the link", "click on the link", "paste the link", "send the link", "send the file",
  "send the document", "send the invite", "send the calendar", "share the link", "share the file",
  "share the document", "share your screen", "stop the share", "download the file",
  "install the app", "update the app", "update your browser", "restart your browser",
  "reload the page", "refresh the page", "close the tab", "close the window", "minimize the window",
  "move the window", "resize the window", "maximize the window",
];

// Small talk that only counts when it is the whole clause. As a prefix these
// would swallow real questions ("what's the time complexity", "are you ready
// to talk about your experience").
const SMALL_TALK_EXACT = new Set([
  "what's your name", "whats your name", "what is your name", "what's the time", "whats the time",
  "what time is it", "how about you", "what about you", "and you", "are you ready",
  "are you ready to start", "are you done", "are you finished", "have you finished",
  "do you have a minute", "do you have time", "do you have a moment", "take your time",
  "go ahead", "please go ahead", "you may start", "you can start", "mute", "unmute",
  "start sharing", "stop sharing",
]);

function isSmallTalk(text: string): boolean {
  return SMALL_TALK_EXACT.has(text) || matchesPrefix(text, SMALL_TALK);
}

// Last words that show the speaker has not finished: the next word is needed
// to make sense of the clause.
const INCOMPLETE_ENDINGS = new Set([
  "a", "an", "the", "this", "that", "these", "those", "my", "your", "our", "their", "his", "her",
  "its", "and", "or", "but", "so", "if", "when", "while", "because", "since", "although",
  "though", "to", "of", "in", "on", "at", "for", "with", "about", "from", "by", "as", "into",
  "over", "under", "between", "among", "through", "during", "without", "within", "than", "then",
  "is", "are", "was", "were", "am", "be", "been", "being", "do", "does", "did", "have", "has",
  "had", "can", "could", "would", "will", "should", "shall", "may", "might", "must",
  "i", "you", "we", "they", "he", "she", "it", "me", "us", "them", "him", "there", "here",
  "what", "why", "how", "when", "where", "who", "which", "whose", "whom", "tell", "describe",
  "explain", "walk", "take", "talk", "speak", "share", "give", "let", "lets", "let's",
  "suppose", "assume", "consider", "imagine", "given", "write", "implement", "solve", "find",
  "sort", "reverse", "optimize", "optimise", "debug", "fix", "design", "calculate", "compute",
  "compare", "difference", "differences", "pros", "cons", "advantages", "disadvantages", "time",
  "space", "big", "start", "go", "please", "not", "no", "any", "some", "every", "each", "all",
  "both", "either", "neither", "more", "most", "less", "least", "very", "quite", "really",
  "just", "only", "also", "such", "too", "like", "make", "build", "create", "handle", "review",
  "test", "list", "define", "add", "remove", "pick", "choose", "convert", "merge", "split",
  "parse", "validate", "prove", "derive", "draw", "refactor", "identify", "code", "want",
  "need", "know", "think", "mean", "say", "see", "look", "come", "get", "put", "set",
  "run", "keep", "leave", "move", "happen", "cause", "prefer", "plan", "try", "learn", "teach",
  "help", "ask", "answer", "discuss", "feel", "believe", "you'd", "i'd", "we'd",
  "they'd", "it's", "that's", "there's", "what's", "who's", "how's", "where's", "when's",
  "whats", "whos", "hows", "wheres", "whens", "id", "youd", "theyd", "its", "thats", "theres",
  "something", "anything", "question", "questions", "scenario", "situation", "example",
]);

// Two-word endings that are fragments even though the last word is a noun.
const INCOMPLETE_PAIRS = new Set([
  // Openers waiting for their object.
  "tell me", "tell us", "walk me", "take me", "talk me", "talk to", "talk about", "speak about",
  "let me", "let us", "let's", "i want", "i'd like", "i would like", "i want to", "i'd like to",
  "i want you", "i'd like you", "you are", "you have", "you were", "we are", "we have", "it is",
  "it was", "there is", "there are", "is there", "are there", "do you", "did you", "have you",
  "are you", "were you", "can you", "could you", "would you", "will you", "should you",
  "what is", "what are", "what was", "what were", "what do", "what did", "what would",
  "what can", "what will", "what should", "what have", "what has", "why is", "why do", "why did",
  "why would", "why can", "how is", "how do", "how did", "how would", "how can", "how will",
  "how should", "how have", "how has", "how to", "how about", "what about", "who is", "who are",
  "who did", "who will", "who would", "who can", "where is", "where do", "where did",
  "where would", "where can", "when is", "when do", "when did", "when would", "when can",
  "which is", "which are", "which do", "which did", "which would", "which can",
  "difference between", "differences between", "pros and", "time complexity",
  "space complexity", "big o", "start with", "go through", "given a", "given the", "given an",
  "suppose you", "assume you", "consider a", "imagine you", "you have a", "you have the",
  "you are given", "please tell", "please describe", "please explain", "please share",
  "please give", "the next", "any other", "what kind", "what type", "what sort",
  "how many", "how much", "how long", "how often", "the difference", "the time", "the space",
  "the pros", "the advantages", "the disadvantages", "can you tell", "could you tell",
  "can you describe", "could you describe", "can you explain", "could you explain",
  "can you walk", "could you walk", "can you give", "could you give", "can you share",
  "could you share", "would you say", "would you describe", "would you tell", "what makes you",
  "share your", "share a", "share an", "give me", "give us", "give an", "show me", "show us",
  "a scenario", "the scenario", "the problem", "the task", "the goal", "the challenge",
  "your task", "my question", "my next", "the question", "i have", "do you have",
  // Announcements: the question itself has not been said yet.
  "here's a", "here is a", "here's the", "here is the", "let me ask", "let me give",
  "let me start", "let me pose", "i have a", "next question", "another question", "one more",
  "the next question", "there is a", "there's a", "suppose the", "assume the", "consider the",
  "imagine the",
]);

// Whole clauses that only announce a question ("I have a question for you",
// "here's a scenario"): the question itself has not been said yet.
const ANNOUNCEMENTS = new Set([
  "i have a question", "i have a question for you", "i have one question",
  "i have a question about your", "i have a question regarding your", "i have a quick question",
  "i want to ask you something", "i want to ask you a question", "i want to ask something",
  "id like to ask you something", "id like to ask you a question", "i'd like to ask you something",
  "i'd like to ask you a question", "i would like to ask you something",
  "i would like to ask you a question", "let me ask you something", "let me ask you a question",
  "let me ask you this", "let me ask something", "let me give you a scenario",
  "let me give you a problem", "let me give you a situation", "let me give you an example",
  "let me start with", "let me start by", "let me think", "let me see", "let me pose a question",
  "next question", "the next question", "another question", "one more question",
  "my question is", "my next question is", "the question is", "the next question is",
  "heres a scenario", "here is a scenario", "heres a problem", "here is a problem",
  "heres a question", "here is a question", "heres a situation", "here is a situation",
  "heres the thing", "here is the thing", "i have a scenario", "i have a problem",
  "i have a situation", "i have a coding question", "i have a design question",
]);

// "Let me ask you about…", "I want to ask how…" — only when the question
// itself follows straight away.
const ASK_INTRO = /^(?:let me ask|i want to ask|i'd like to ask|id like to ask|i would like to ask|can i ask|may i ask|could i ask)(?: you)? (?:about|how|what|why|when|where|who|which|whether|if)\b/;

// The first word of a clause that is the speaker talking about their own
// work ("first I built the API") rather than giving a task.
const FIRST_PERSON = new Set(["i", "we", "my", "our"]);

// Pronouns that can be the object of a three-word subject question.
const OBJECT_PRONOUNS = new Set(["you", "your", "me", "us", "it", "them", "him", "her", "this", "that"]);

// The temporal adverbs in AMBIGUOUS_TASKS.
const TEMPORAL = new Set(["now", "then", "first", "next"]);

// What may follow "now / then / first / next" when a task is being set. Verbs
// that announce something ("now let me think", "next is the design round") are
// deliberately missing.
const TEMPORAL_VERBS = new Set([
  "write", "implement", "solve", "code", "sort", "reverse", "optimize", "optimise", "debug",
  "fix", "design", "calculate", "compute", "compare", "define", "list", "find", "test",
  "review", "handle", "build", "create", "add", "remove", "pick", "choose", "convert", "merge",
  "split", "parse", "validate", "read", "count", "print", "run", "improve", "reduce",
  "increase", "maximize", "minimize", "measure", "estimate", "predict", "rank", "group",
  "filter", "identify", "refactor", "prove", "derive", "draw", "take", "make", "move",
  "change", "update", "check", "try", "use", "keep", "go", "start", "tell", "describe",
  "explain", "walk", "talk", "share", "give", "show", "consider", "imagine", "suppose",
  "assume", "given", "fill", "swap", "rotate", "shift", "insert", "delete", "replace",
  "rename", "copy", "clone", "return", "call", "apply", "iterate", "traverse", "visit",
]);

// A verb-like word: its presence means a clause of four or more words has a
// predicate and can stand on its own.
const VERBS = new Set([
  "be", "being", "been", "am", "have", "has", "had", "do", "does", "did", "is", "are", "was",
  "were", "go", "going", "went", "gone", "make", "made", "take", "took", "taken", "use", "used",
  "using", "work", "worked", "working", "build", "built", "design", "designed", "handle", "handled",
  "manage", "managed", "lead", "led", "write", "wrote", "written", "implement", "implemented",
  "solve", "solved", "find", "found", "sort", "sorted", "reverse", "reversed", "optimize",
  "optimized", "optimise", "optimised", "debug", "debugged", "fix", "fixed", "explain",
  "explained", "describe", "described", "tell", "told", "share", "shared", "give", "gave",
  "given", "know", "knew", "known", "think", "thought", "want", "wanted", "need", "needed",
  "mean", "meant", "say", "said", "see", "saw", "seen", "look", "looked", "come", "came", "get",
  "got", "put", "set", "run", "ran", "keep", "kept", "leave", "left", "start", "started", "stop",
  "stopped", "move", "moved", "happen", "happened", "cause", "caused", "choose", "chose",
  "chosen", "prefer", "preferred", "plan", "planned", "try", "tried", "learn", "learned",
  "teach", "taught", "help", "helped", "ask", "asked", "answer", "answered", "discuss",
  "discussed", "talk", "talked", "speak", "spoke", "spoken", "understand", "understood", "feel",
  "felt", "believe", "believed", "like", "liked", "love", "loved", "hate", "hated", "enjoy",
  "enjoyed", "create", "created", "add", "added", "remove", "removed", "convert", "converted",
  "merge", "merged", "split", "parse", "parsed", "validate", "validated", "test", "tested",
  "review", "reviewed", "refactor", "refactored", "identify", "identified", "define", "defined",
  "list", "listed", "compare", "compared", "calculate", "calculated", "compute", "computed",
  "prove", "proved", "derive", "derived", "draw", "drew", "drawn", "pick", "picked",
  "consider", "considered", "imagine", "imagined", "suppose", "supposed", "assume", "assumed",
  "walk", "walked", "continue", "continued", "elaborate", "clarify", "clarified", "mention",
  "mentioned", "summarize", "summarized", "summarise", "summarised", "outline", "outlined",
  "demonstrate", "demonstrated", "show", "showed", "shown", "face", "faced", "deal", "dealt",
  "improve", "improved", "reduce", "reduced", "increase", "increased", "achieve", "achieved",
  "deliver", "delivered", "own", "owned", "maintain", "maintained", "migrate", "migrated",
  "deploy", "deployed", "scale", "scaled", "debugging", "coding", "programming", "shipping",
  "launch", "launched", "grow", "grew", "grown", "join", "joined", "quit", "stay",
  "stayed", "decide", "decided", "select", "selected", "apply", "applied",
  "hire", "hired", "fire", "fired", "train", "trained", "mentor", "mentored", "coach", "coached",
]);

// Verbs that follow a WH-phrase directly, because the WH-phrase is the
// subject: "what motivates you", "which approach works best", "who manages you".
const SUBJECT_VERB_BASES = [
  "motivate", "drive", "inspire", "excite", "interest", "attract", "make", "take", "cause",
  "lead", "bring", "give", "tell", "teach", "help", "keep", "let", "allow", "enable",
  "prevent", "stop", "require", "need", "mean", "suggest", "indicate", "show", "prove",
  "happen", "occur", "exist", "work", "run", "handle", "manage", "own", "depend", "rely",
  "differ", "vary", "matter", "count", "affect", "impact", "influence", "determine", "define",
  "involve", "include", "contain", "consist", "become", "seem", "appear", "look", "sound",
  "feel", "cost", "last", "fit", "suit", "match", "lack", "miss", "have", "do", "go", "come",
  "get", "put", "set", "say", "think", "know", "want", "like", "love", "prefer", "enjoy",
  "hate", "worry", "care", "hope", "wish", "expect", "plan", "intend", "aim", "try", "fail",
  "succeed", "struggle", "learn", "study", "graduate", "move", "relocate", "travel", "commute",
  "live", "stay", "join", "leave", "quit", "resign", "retire", "apply", "interview", "hire",
  "recruit", "train", "mentor", "coach", "supervise", "coordinate", "organize", "prioritize",
  "delegate", "escalate", "resolve", "negotiate", "persuade", "convince", "encourage",
  "support", "assist", "guide", "explain", "describe", "present", "demonstrate", "showcase",
  "highlight", "emphasize", "focus", "specialize", "excel", "possess", "hold", "maintain",
  "preserve", "protect", "secure", "defend", "exploit", "patch", "upgrade", "update", "migrate",
  "refactor", "rewrite", "redesign", "rebuild", "optimize", "optimise", "improve", "enhance",
  "boost", "reduce", "cut", "save", "spend", "waste", "lose", "gain", "earn", "generate",
  "produce", "create", "build", "develop", "design", "implement", "code", "program", "test",
  "debug", "fix", "solve", "troubleshoot", "investigate", "analyze", "analyse", "evaluate",
  "assess", "measure", "monitor", "track", "report", "document", "review", "audit", "approve",
  "reject", "accept", "decline", "offer", "provide", "supply", "deliver", "ship", "launch",
  "release", "deploy", "scale", "grow", "expand", "increase", "decrease", "rise", "fall",
  "drop", "change", "shift", "transform", "convert", "adapt", "adjust", "configure",
  "customize", "integrate", "connect", "merge", "split", "separate", "group", "partition",
  "shard", "replicate", "sync", "restore", "recover", "crash", "break", "hang", "freeze",
  "leak", "overflow", "catch", "throw", "log", "trace", "profile", "benchmark", "load",
  "simulate", "verify", "validate", "check", "ensure", "guarantee", "commit", "push", "pull",
  "clone", "fork", "publish", "subscribe", "consume", "send", "receive", "fetch", "query",
  "search", "filter", "sort", "order", "rank", "cache", "invalidate", "refresh", "expire",
  "evict", "schedule", "queue", "process", "execute", "invoke", "call", "trigger", "emit",
  "route", "forward", "redirect", "balance", "distribute", "assign", "allocate", "lock",
  "unlock", "wait", "block", "notify", "signal", "spawn", "exit", "terminate", "abort",
  "cancel", "retry", "renew", "revoke", "grant", "deny", "restrict", "limit", "throttle",
  "round", "truncate", "parse", "format", "serialize", "encode", "decode", "encrypt",
  "decrypt", "hash", "sign", "compress", "upload", "download", "stream", "buffer", "batch",
  "face", "deal", "overcome", "choose", "pick", "select", "decide", "write", "read", "speak",
  "talk", "communicate", "collaborate", "contribute", "participate", "attend", "add",
  "remove", "replace", "insert", "delete", "copy", "swap", "rotate", "reverse", "calculate",
  "compute", "compare", "list", "identify", "draw", "derive", "imagine", "suppose", "assume",
  "consider", "walk", "continue", "mention", "summarize", "summarise", "outline", "illustrate",
  "elaborate", "clarify", "answer", "ask", "discuss", "understand", "believe", "fear",
  "remember", "forget", "notice", "realize", "realise", "discover", "find", "start", "finish",
  "complete", "begin", "end", "open", "close", "behave", "react", "respond", "perform",
  "function", "operate", "serve", "cover", "address", "tackle", "win", "charge", "pay",
  "budget", "invest", "export", "import", "install", "reset", "clear", "fill", "return",
  "print", "display", "render", "enable", "disable", "pause", "resume", "restart", "mount",
  "bind", "extend", "override", "instantiate", "initialize", "destroy", "compile", "interpret",
  "tokenize", "lint", "bundle", "transpile", "mock", "stub", "assert", "stress", "revert",
  "undo", "memoize", "prefetch", "preload", "defer", "enqueue", "dequeue", "pop", "peek",
  "poll", "upsert", "rename", "append", "prepend", "concat", "slice", "splice", "trim", "pad",
  "aggregate", "pivot", "dedupe", "locate", "sanitize", "escape", "decompress", "archive",
  "extract", "zip", "pipe", "proxy", "dispatch", "broadcast", "request", "reply", "allow",
  "permit", "forbid", "preempt", "triage", "diagnose", "reproduce", "isolate", "mitigate",
  "remediate", "hotfix", "ramp", "autoscale", "mirror", "deprecate", "provision", "free",
  "acquire", "wake", "yield", "suspend", "halt", "reconfigure", "downgrade", "stand", "sit",
  "sleep", "eat", "drink", "play", "watch", "listen",
];

function thirdPerson(base: string): string {
  if (/(?:s|x|z|ch|sh|o)$/.test(base)) return `${base}es`;
  if (/[^aeiou]y$/.test(base)) return `${base.slice(0, -1)}ies`;
  return `${base}s`;
}

function pastTense(base: string): string {
  if (base.endsWith("e")) return `${base}d`;
  if (/[^aeiou]y$/.test(base)) return `${base.slice(0, -1)}ied`;
  if (base.endsWith("c")) return `${base}ked`;
  return `${base}ed`;
}

const SUBJECT_VERBS = new Set([
  ...VERBS,
  ...SUBJECT_VERB_BASES,
  ...SUBJECT_VERB_BASES.map(thirdPerson),
  ...SUBJECT_VERB_BASES.map(pastTense),
  // Irregular past forms that are not in VERBS.
  "brought", "drove", "overcame", "began", "broke", "fell", "rose", "won", "lost", "spent",
  "sent", "caught", "held", "stood", "sat", "slept", "ate", "drank", "played", "watched",
  "listened", "became", "seemed", "appeared", "looked", "sounded", "cost", "lasted", "fitted",
  "suited", "matched", "lacked", "missed", "worried", "cared", "hoped", "wished", "expected",
  "planned", "intended", "aimed", "tried", "failed", "succeeded", "struggled", "learned",
  "learnt", "studied", "graduated", "moved", "relocated", "travelled", "traveled", "commuted",
  "lived", "resigned", "retired", "interviewed", "recruited", "supervised", "coordinated",
  "organized", "prioritized", "delegated", "escalated", "resolved", "negotiated", "persuaded",
  "convinced", "encouraged", "supported", "assisted", "guided", "explained", "described",
  "presented", "demonstrated", "showcased", "highlighted", "emphasized", "focused",
  "specialized", "excelled", "possessed", "maintained", "preserved", "protected", "secured",
  "defended", "exploited", "patched", "upgraded", "updated", "migrated", "refactored", "rewrote",
  "redesigned", "rebuilt", "optimized", "optimised", "improved", "enhanced", "boosted",
  "reduced", "cut", "saved", "wasted", "gained", "earned", "generated", "produced", "created",
  "developed", "designed", "implemented", "coded", "programmed", "tested", "debugged", "fixed",
  "solved", "troubleshot", "investigated", "analyzed", "analysed", "evaluated", "assessed",
  "measured", "monitored", "tracked", "reported", "documented", "reviewed", "audited",
  "approved", "rejected", "accepted", "declined", "offered", "provided", "supplied",
  "delivered", "shipped", "launched", "released", "deployed", "scaled", "expanded",
  "increased", "decreased", "dropped", "changed", "shifted", "transformed", "converted",
  "adapted", "adjusted", "configured", "customized", "integrated", "connected", "merged",
  "separated", "grouped", "partitioned", "sharded", "replicated", "synced", "restored",
  "recovered", "crashed", "hung", "froze", "leaked", "overflowed", "caught", "threw", "logged",
  "traced", "profiled", "benchmarked", "loaded", "simulated", "verified", "validated",
  "checked", "ensured", "guaranteed", "committed", "pushed", "pulled", "cloned", "forked",
  "published", "subscribed", "consumed", "received", "fetched", "queried", "searched",
  "filtered", "sorted", "ordered", "ranked", "cached", "invalidated", "refreshed", "expired",
  "evicted", "scheduled", "queued", "processed", "executed", "invoked", "called", "triggered",
  "emitted", "routed", "forwarded", "redirected", "balanced", "distributed", "assigned",
  "allocated", "locked", "unlocked", "waited", "blocked", "notified", "signaled", "spawned",
  "exited", "terminated", "aborted", "cancelled", "canceled", "retried", "renewed", "revoked",
  "granted", "denied", "restricted", "limited", "throttled", "rounded", "truncated", "parsed",
  "formatted", "serialized", "encoded", "decoded", "encrypted", "decrypted", "hashed", "signed",
  "compressed", "uploaded", "downloaded", "streamed", "buffered", "batched", "picked", "read",
  "talked", "communicated", "collaborated", "contributed", "participated", "attended", "added",
  "removed", "replaced", "inserted", "deleted", "copied", "swapped", "rotated", "reversed",
  "calculated", "computed", "compared", "listed", "identified", "derived", "imagined",
  "supposed", "assumed", "considered", "walked", "continued", "mentioned", "summarized",
  "summarised", "outlined", "illustrated", "elaborated", "clarified", "answered", "asked",
  "discussed", "believed", "feared", "remembered", "forgot", "noticed", "realized", "realised",
  "discovered", "started", "finished", "completed", "ended", "opened", "closed", "behaved",
  "reacted", "responded", "performed", "functioned", "operated", "served", "covered",
  "addressed", "tackled", "charged", "paid", "budgeted", "invested", "exported", "imported",
  "installed", "reset", "cleared", "filled", "returned", "printed", "displayed", "rendered",
  "enabled", "disabled", "paused", "resumed", "restarted", "mounted", "bound", "extended",
  "overrode", "instantiated", "initialized", "destroyed", "compiled", "interpreted",
  "tokenized", "linted", "bundled", "transpiled", "mocked", "stubbed", "asserted", "stressed",
  "reverted", "undid", "memoized", "prefetched", "preloaded", "deferred", "enqueued",
  "dequeued", "popped", "peeked", "polled", "upserted", "renamed", "appended", "prepended",
  "concatenated", "sliced", "spliced", "trimmed", "padded", "aggregated", "pivoted", "deduped",
  "located", "sanitized", "escaped", "decompressed", "archived", "extracted", "zipped", "piped",
  "proxied", "dispatched", "broadcast", "requested", "replied", "allowed", "permitted",
  "forbade", "preempted", "triaged", "diagnosed", "reproduced", "isolated", "mitigated",
  "remediated", "hotfixed", "ramped", "autoscaled", "mirrored", "deprecated", "provisioned",
  "freed", "acquired", "woke", "yielded", "suspended", "halted", "reconfigured", "downgraded",
]);

// ── Text helpers ────────────────────────────────────────────────────────────

function stripLeadIns(text: string): string {
  let out = text;
  for (let i = 0; i < 4; i++) {
    const next = LEAD_INS.find((lead) => out.startsWith(`${lead} `));
    if (!next) break;
    out = out.slice(next.length).trim();
  }
  return out;
}

/** Lower-cases and keeps letters, digits, apostrophes and "?". */
function normalizeClause(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/[‘’“”`]/g, "'")
    .replace(/[–—]/g, " ")
    .replace(/[^\p{L}\p{N}'?\s]/gu, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function withoutMark(text: string): string {
  return text.replace(/[?\s]+$/g, "").trim();
}

/** True when the clause starts with one of the phrases (whole word match). */
function matchesPrefix(text: string, list: string[]): boolean {
  for (const phrase of list) {
    if (text === phrase) return true;
    if (text.startsWith(`${phrase} `)) return true;
    // Entries written with an apostrophe also match it stripped ("what's" /
    // "whats"), because live transcripts drop it.
    if (phrase.includes("'")) {
      const bare = phrase.replace(/'/g, "");
      if (text === bare || text.startsWith(`${bare} `)) return true;
    }
  }
  return false;
}

/** True when the text contains the word "question" (as a word). */
function mentionsQuestion(text: string): boolean {
  return /\bquestions?\b/.test(text);
}

function isParticiple(word: string | undefined): boolean {
  return !!word && word.length > 4 && (word.endsWith("ing") || word.endsWith("ed"));
}

function isWh(word: string | undefined): boolean {
  if (!word) return false;
  if (WH_WORDS.has(word)) return true;
  return /^(what|who|where|when|why|how|which)'(s|re|d|ll)$/.test(word);
}

function hasCodingWord(words: string[], text: string): boolean {
  return words.some((w) => CODING_WORDS.has(w)) || CODING_PHRASES.some((p) => text.includes(p));
}

// ── Clause scoring ──────────────────────────────────────────────────────────

interface ClauseScore {
  score: number;
  reason: QuestionReason;
}

const NO: ClauseScore = { score: 0.1, reason: "statement" };
const TOO_SHORT: ClauseScore = { score: 0.15, reason: "too-short" };

function scoreClause(rawClause: string, explicit: boolean): ClauseScore {
  const text = normalizeClause(rawClause);
  if (!text) return { score: 0, reason: "empty" };
  const bare = withoutMark(text);
  const words = bare.split(" ").filter(Boolean);

  // Acknowledgements never count, with or without a question mark.
  if (FILLERS.includes(bare)) return { score: 0.05, reason: "filler" };

  // Greetings, audio checks and meeting logistics never count either.
  if (isSmallTalk(bare)) return { score: 0.05, reason: "small-talk" };

  // Phrases that are questions wherever they appear, however short.
  if (QUESTION_PHRASES.some((re) => re.test(bare))) return { score: 0.85, reason: "phrase" };

  // Two- and three-word questions that are complete on their own ("why not",
  // "so what", "tell me more").
  if (!explicit && words.length <= 3 && SHORT_QUESTIONS.has(bare)) {
    return { score: 0.75, reason: "short-question" };
  }

  const core = stripLeadIns(bare);
  if (FILLERS.includes(core)) return { score: 0.05, reason: "filler" };
  if (isSmallTalk(core)) return { score: 0.05, reason: "small-talk" };
  if (ANNOUNCEMENTS.has(core)) return { score: 0.2, reason: "statement" };
  const coreWords = core.split(" ").filter(Boolean);
  const w0 = coreWords[0];
  const w1 = coreWords[1];

  // Languages whose question words are not at the start, or that mark a
  // question with a particle at the end.
  if (
    TURKISH_ANYWHERE.some((re) => re.test(core)) ||
    CJK_QUESTION_WORDS.some((re) => re.test(core)) ||
    CJK_QUESTION_ENDINGS.test(core) ||
    CJK_PROMPTS.test(core)
  ) {
    return { score: explicit ? 0.97 : 0.88, reason: "other-language" };
  }

  // A single word is never enough without punctuation.
  if (!explicit && coreWords.length < 2) return TOO_SHORT;

  if (!explicit && coreWords.length <= 3 && SHORT_QUESTIONS.has(core)) {
    return { score: 0.75, reason: "short-question" };
  }
  // Anything else that short needs a question mark.
  const short = !explicit && coreWords.length < 4;

  // Yes/no inversion: an auxiliary followed by its subject ("do you",
  // "is there", "can I", "have they", "isn't it").
  if (w0 && w1 && AUX.has(w0) && SUBJECT.has(w1)) {
    if (short) return TOO_SHORT;
    return { score: explicit ? 0.97 : 0.88, reason: "yes-no" };
  }

  // WH-questions.
  if (isWh(w0)) {
    let inverted = /'(s|re|d|ll)$/.test(w0);
    if (!inverted) {
      for (let i = 1; i <= 4; i++) {
        const aux = coreWords[i];
        if (!aux || !AUX.has(aux)) continue;
        if (w0 === "how" && i > 1) break;
        // A subject before the auxiliary makes this an embedded question
        // ("how it was designed"), not inversion.
        if (coreWords.slice(1, i).some((w) => BLOCKING_SUBJECT.has(w))) break;
        const next = coreWords[i + 1];
        if (SUBJECT.has(next) || isParticiple(next)) {
          inverted = true;
          break;
        }
      }
    }
    if (inverted) {
      if (short) return TOO_SHORT;
      return { score: explicit ? 0.97 : 0.92, reason: "wh-inversion" };
    }
    // The WH-phrase is the subject, so its verb follows it directly
    // ("what motivates you", "which approach works best", "who manages you").
    // A subject in between makes it an embedded question instead
    // ("how it works"), and so does an auxiliary right after the verb
    // ("how changes are deployed").
    for (let i = 1; i <= 2; i++) {
      const verb = coreWords[i];
      if (!verb || BLOCKING_SUBJECT.has(verb)) break;
      if (!SUBJECT_VERBS.has(verb)) continue;
      if (AUX.has(coreWords[i + 1])) break;
      // "what motivates you" is complete; "what tests" on its own is not.
      if (short && !(i === 1 && OBJECT_PRONOUNS.has(coreWords[2]))) return TOO_SHORT;
      return { score: explicit ? 0.97 : 0.9, reason: "wh-subject" };
    }
    if (WH_PATTERNS.has(coreWords.slice(0, 2).join(" "))) {
      if (short && coreWords.length < 3) return TOO_SHORT;
      return { score: explicit ? 0.97 : 0.88, reason: "wh-pattern" };
    }
    if ((w0 === "whose" || w0 === "whom") && (!w1 || !BLOCKING_SUBJECT.has(w1))) {
      if (short) return TOO_SHORT;
      return { score: explicit ? 0.97 : 0.8, reason: "wh-pattern" };
    }
    if (w1 && BLOCKING_SUBJECT.has(w1)) {
      // "what I mean is", "how it works", "what the team has done".
      return explicit ? { score: 0.95, reason: "question-mark" } : NO;
    }
    // A WH-word followed by anything else ("what experience", "why kubernetes")
    // is a fragment or a topic, which only counts right after an answer.
    return explicit
      ? { score: 0.95, reason: "question-mark" }
      : { score: 0.55, reason: "topic" };
  }

  // "Let me ask you about…", "I want to ask how…" — the question has to
  // follow straight away, or it is only the announcement of one.
  if (ASK_INTRO.test(core)) return { score: 0.85, reason: "opener" };

  // Interview prompts: "tell me about", "walk me through", "I'd like you to".
  if (matchesPrefix(core, PROMPT_OPENERS)) {
    return explicit
      ? { score: 0.99, reason: "opener+question-mark" }
      : { score: 0.85, reason: "opener" };
  }

  // Coding and system-design tasks: "write a function", "given a sorted array".
  if (matchesPrefix(core, TASK_OPENERS)) {
    return explicit
      ? { score: 0.9, reason: "task+question-mark" }
      : { score: 0.72, reason: "task" };
  }

  // Verbs that are also ordinary sentence starters. They only count when a
  // coding word is in the clause, the speaker is not talking about their own
  // work, and — after "now / then / first / next" — a verb follows.
  if (matchesPrefix(core, AMBIGUOUS_TASKS) && !FIRST_PERSON.has(w1)) {
    const imperative = !TEMPORAL.has(w0) || TEMPORAL_VERBS.has(w1);
    if (imperative && hasCodingWord(coreWords, core)) {
      return explicit
        ? { score: 0.9, reason: "task+question-mark" }
        : { score: 0.7, reason: "task" };
    }
  }

  // Hinglish openers.
  if (matchesPrefix(core, HINGLISH_OPENERS)) {
    return { score: explicit ? 0.97 : 0.85, reason: "hinglish" };
  }

  // Other languages.
  for (const list of Object.values(OTHER_LANGUAGE_OPENERS)) {
    if (matchesPrefix(core, list)) {
      return { score: explicit ? 0.97 : 0.85, reason: "other-language" };
    }
  }
  // A question mark or a tag question is trusted down to two words.
  if (explicit) {
    return words.length >= 2 ? { score: 0.95, reason: "question-mark" } : { score: 0.3, reason: "too-short" };
  }

  // "I have a question about the next round" is a statement about a question,
  // not a question — and the interviewer is the one who asks anyway.
  if (mentionsQuestion(bare)) return { score: 0.3, reason: "mentions-question" };

  // Without any signal a live-transcript fragment needs a predicate: a short
  // noun phrase ("your notice period") is only a topic, and only counts right
  // after an answer.
  const hasVerb = words.some((w) => VERBS.has(w) || AUX.has(w));
  if (!hasVerb && words.length <= 6) {
    return words.length >= 2 ? { score: 0.55, reason: "topic" } : TOO_SHORT;
  }
  if (words.length < 4) return TOO_SHORT;

  return NO;
}

// ── Completeness ────────────────────────────────────────────────────────────

/**
 * True when the text reads as a finished question: it ends with a question
 * mark, or it has a predicate and does not stop on a word that needs the next
 * one. "how would you design a rate limiter" is complete, "how would you" and
 * "your experience with" are not.
 */
export function isCompleteQuestion(raw: string): boolean {
  const text = normalizeClause(raw ?? "");
  if (!text) return false;
  if (text.endsWith("?")) return true;
  const bare = withoutMark(text);
  if (!bare) return false;
  if (SHORT_QUESTIONS.has(bare)) return true;
  const words = bare.split(" ").filter(Boolean);
  if (words.length < 4) return false;
  const last = words[words.length - 1];
  if (INCOMPLETE_ENDINGS.has(last)) return false;
  if (INCOMPLETE_PAIRS.has(words.slice(-2).join(" "))) return false;
  const hasVerb = words.some((w) => VERBS.has(w) || AUX.has(w));
  return hasVerb || words.length >= 7;
}

// ── Public API ──────────────────────────────────────────────────────────────

/** Splits on sentence ends and keeps whether each sentence had a "?". */
function splitSentences(text: string): { text: string; mark: boolean }[] {
  const out: { text: string; mark: boolean }[] = [];
  const re = /[^.!?;]+[.!?;]*/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    const body = m[0];
    const mark = body.includes("?");
    const clean = body.replace(/[.!?;]+$/g, "").trim();
    if (clean) out.push({ text: clean, mark });
  }
  return out;
}

// A comma, a colon, a dash or a conjunction starts a new clause.
const SOFT_BOUNDARY = /,\s*|:\s*|\s+-\s+|\s+(?:and|but|so|then|also|because|although|though|since|while|whereas|however|plus|or)\s+/;

// A tag that asks for confirmation of what was just said: the statement it
// follows is a question.
const REAL_TAG = /,\s*(?:right|correct|isn't it|isnt it|is that right|is that correct|is that clear|don't you think|dont you think|am i right|isn't that right|isnt that right|true|yes|no|yeah)$/;
// A tag that only checks the call logistics ("…, is that okay").
const LOGISTICS_TAG = /,\s*(?:okay|ok|is that okay|does that make sense)$/;

export function detectQuestion(raw: string, context?: QuestionContext): QuestionVerdict {
  const original = (raw ?? "").toLowerCase().replace(/\s+/g, " ").trim();
  const complete = isCompleteQuestion(raw);
  if (!original) return { isQuestion: false, confidence: 0, reason: "empty", complete: false };

  const bare = withoutMark(normalizeClause(original));
  if (!bare) return { isQuestion: false, confidence: 0, reason: "empty", complete: false };

  const sentences = splitSentences(original);
  // A whole utterance that is an acknowledgement or a piece of small talk.
  if (FILLERS.includes(bare)) return { isQuestion: false, confidence: 0.05, reason: "filler", complete };
  if (sentences.length <= 1 && isSmallTalk(bare)) {
    return { isQuestion: false, confidence: 0.05, reason: "small-talk", complete };
  }

  let best: ClauseScore = { score: 0, reason: "statement" };
  for (const sentence of sentences) {
    const realTag = REAL_TAG.test(sentence.text);
    const logisticsTag = !realTag && LOGISTICS_TAG.test(sentence.text);
    if (realTag || logisticsTag) {
      // The statement and its tag are scored apart: a real tag makes the
      // statement a question, a logistics tag is small talk.
      const cut = sentence.text.lastIndexOf(",");
      const parts: [string, boolean][] = [
        [sentence.text.slice(0, cut), sentence.mark || realTag],
        [sentence.text.slice(cut + 1), true],
      ];
      for (const [part, explicit] of parts) {
        for (const candidate of [part, ...part.split(SOFT_BOUNDARY)]) {
          const scored = scoreClause(candidate, explicit);
          if (scored.score > best.score) best = scored;
        }
      }
      continue;
    }
    // The whole sentence, then its clauses: a question is often the second
    // one ("the cache is full, how would you fix it").
    const candidates = [sentence.text, ...sentence.text.split(SOFT_BOUNDARY)];
    for (const candidate of candidates) {
      const scored = scoreClause(candidate, sentence.mark);
      if (scored.score > best.score) best = scored;
    }
  }

  let threshold = context?.afterAnswer ? FOLLOW_UP_THRESHOLD : THRESHOLD;
  // The first seconds of a call are nearly all small talk: only a clear
  // question counts. A task is exempt — nobody sets one as small talk.
  const isTask = best.reason === "task" || best.reason === "task+question-mark";
  if (context?.earlyInCall && !isTask) threshold = Math.max(threshold, STRICT_THRESHOLD);
  // Poorly recognised words are not trusted for anything less than a clear
  // question either.
  if (typeof context?.confidence === "number" && context.confidence < LOW_CONFIDENCE) {
    threshold = Math.max(threshold, STRICT_THRESHOLD);
  }
  return { isQuestion: best.score >= threshold, confidence: best.score, reason: best.reason, complete };
}

/** Convenience wrapper for call sites that only need the boolean. */
export function isQuestion(raw: string, context?: QuestionContext): boolean {
  return detectQuestion(raw, context).isQuestion;
}
