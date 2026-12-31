// Reasoning models served through OpenAI-shaped gateways often put their
// chain-of-thought in the answer text itself, wrapped in `<think>…</think>`
// (Nemotron, DeepSeek, GLM and Qwen thinking modes via Requesty, the
// Hugging Face router and friends merge the reasoning field into content).
// That is the model's working, never the reply, so every provider passes
// its text through this filter before yielding.
//
// Stateful across chunks: a tag can be split anywhere between two pieces
// ("<thi" + "nk>…"), so a possible tag at the buffer's tail is held back
// until more text — or flush() at the end of the stream — decides it.
// Outside a think block, think tags are dropped (openers enter a block,
// stray closers are discarded); inside one, everything is discarded up to
// the closer. A block that never closes is discarded whole at flush():
// the model never answered out loud.
//
// Tag names match case-insensitively and may carry attributes
// (`<think>`, `<think >`, `<think type="…">`). A `<` that does not start
// one of these tags is ordinary text and passes through untouched.
// Mirrored in rust/crates/cloakiq-core/src/provider.rs (ThinkFilter).
const THINK_TAGS = new Set(["think", "thinking", "reasoning", "thought", "antml:thinking"]);

const isNameChar = (ch: string): boolean =>
  (ch >= "a" && ch <= "z") ||
  (ch >= "A" && ch <= "Z") ||
  (ch >= "0" && ch <= "9") ||
  ch === ":" ||
  ch === "-" ||
  ch === "_";

const isSpace = (ch: string): boolean => ch === " " || ch === "\t" || ch === "\n" || ch === "\r";

export class ThinkFilter {
  private buf = "";
  private inThink = false;

  /** Feeds one piece of answer text; returns what may be shown of it now. */
  push(text: string): string {
    this.buf += text;
    let out = "";
    for (;;) {
      const lt = this.buf.indexOf("<");
      if (lt === -1) {
        if (!this.inThink) out += this.buf;
        this.buf = "";
        break;
      }
      let j = lt + 1;
      let closing = false;
      if (j < this.buf.length && this.buf[j] === "/") {
        closing = true;
        j++;
      }
      let k = j;
      while (k < this.buf.length && isNameChar(this.buf[k])) k++;
      if (k >= this.buf.length) {
        // The buffer ends inside a possible tag: emit or discard the
        // prefix and hold the rest for the next piece.
        if (!this.inThink) out += this.buf.slice(0, lt);
        this.buf = this.buf.slice(lt);
        break;
      }
      const name = this.buf.slice(j, k).toLowerCase();
      const after = this.buf[k];
      if (THINK_TAGS.has(name) && (after === ">" || after === "/" || isSpace(after))) {
        const gt = this.buf.indexOf(">", k);
        if (gt === -1) {
          if (!this.inThink) out += this.buf.slice(0, lt);
          this.buf = this.buf.slice(lt);
          break;
        }
        if (!this.inThink) out += this.buf.slice(0, lt);
        this.buf = this.buf.slice(gt + 1);
        this.inThink = !closing;
        continue;
      }
      // Not a think tag: ordinary text.
      if (!this.inThink) out += this.buf.slice(0, lt + 1);
      this.buf = this.buf.slice(lt + 1);
    }
    return out;
  }

  /** The stream is over: whatever is held back and is not inside a think
   *  block is real text; an unclosed block is discarded. */
  flush(): string {
    if (this.inThink) {
      this.buf = "";
      this.inThink = false;
      return "";
    }
    const out = this.buf;
    this.buf = "";
    return out;
  }
}

/** A whole answer through the filter at once (whole-body providers). */
export function stripThink(text: string): string {
  const filter = new ThinkFilter();
  return filter.push(text) + filter.flush();
}
