// The live prompt is trimmed; coding answers come back in three
// labelled sections.
import test from "node:test";
import assert from "node:assert/strict";
import {
  buildChatPrompt,
  buildFollowUpPrompt,
  buildLiveInterviewPrompt,
  buildPrompt,
  buildSessionContext,
  estimateTokens,
} from "../src/lib/prompts";
import { parseAnswerSections } from "../src/lib/answerSections";
import type { CandidateProfile, InterviewSession } from "../src/store/useStore";

const fill = (n: number) => "word ".repeat(Math.floor(n / 5)).trim();

const typicalProfile: CandidateProfile = {
  fullName: "Rahul Sharma", email: "r@example.com", phone: "9999999999", location: "Lucknow, India",
  summary: "Backend engineer with 6 years of experience building high-throughput payment systems in Java and Spring Boot. Led a team of 4 engineers, reduced p99 latency by 40% and migrated a monolith to microservices on AWS.",
  skills: "Java, Spring Boot, Kafka, PostgreSQL, AWS, Docker, Kubernetes, Redis, Terraform, GraphQL",
  experience: "Senior Software Engineer at FinPay (2022-present): designed the settlement service handling 2M transactions/day; Software Engineer at ShopNow (2019-2022): built order and inventory microservices, introduced Kafka event streaming.",
  projects: "Settlement engine: Java, Kafka, PostgreSQL, 2M tx/day, 99.99% availability. Inventory service: Spring Boot, Redis cache, reduced stock lookup latency from 120 ms to 8 ms.",
  education: "B.Tech in Computer Science, IIT Kanpur, 2019",
  certifications: "AWS Certified Solutions Architect – Associate",
  linkedin: "linkedin.com/in/rahul", github: "github.com/rahul",
};
const typical: InterviewSession = {
  companyName: "Acme Corp", position: "Senior Backend Engineer", language: "English",
  description: "We are looking for a senior backend engineer with 5+ years of experience in Java, Spring Boot, Kafka, PostgreSQL and AWS. You will lead the design of our payments platform, mentor engineers and work closely with product teams. Nice to have: Kubernetes, Terraform, GraphQL.",
  profile: typicalProfile,
};
// Every field at the size the resume importer allows, and a long job description.
const full: InterviewSession = {
  companyName: "Acme Corp", position: "Senior Backend Engineer", language: "English",
  description: fill(3000),
  profile: {
    fullName: fill(80), email: fill(120), phone: fill(40), location: fill(80),
    summary: fill(600), skills: fill(600), experience: fill(1400), projects: fill(1400),
    education: fill(350), certifications: fill(350), linkedin: fill(100), github: fill(100),
  },
};

const TECHNICAL = "what is the difference between a process and a thread";
const PERSONAL = "tell me about yourself";

// Token counts of the 3.5.2 prompt for exactly these inputs (measured with
// `git show HEAD:src/lib/prompts.ts`; chars / 4).
const BEFORE = {
  typical: { technical: 1092, personal: 1101 },
  full: { technical: 2823, personal: 2832 },
};

test("the live prompt is at most 1,200 tokens, even with a maximum-size resume", () => {
  for (const session of [typical, full, null]) {
    for (const q of [TECHNICAL, PERSONAL]) {
      const tokens = estimateTokens(buildLiveInterviewPrompt(q, session));
      assert.ok(tokens <= 1200, `${tokens} tokens for "${q}"`);
    }
  }
});

test("the live prompt is at least 25 percent smaller than in 3.5.2", () => {
  const after = {
    typical: {
      technical: estimateTokens(buildLiveInterviewPrompt(TECHNICAL, typical)),
      personal: estimateTokens(buildLiveInterviewPrompt(PERSONAL, typical)),
    },
    full: {
      technical: estimateTokens(buildLiveInterviewPrompt(TECHNICAL, full)),
      personal: estimateTokens(buildLiveInterviewPrompt(PERSONAL, full)),
    },
  };
  for (const session of ["typical", "full"] as const) {
    for (const kind of ["technical", "personal"] as const) {
      const drop = 1 - after[session][kind] / BEFORE[session][kind];
      assert.ok(drop >= 0.25, `${session} ${kind}: only ${(drop * 100).toFixed(1)}% smaller (${BEFORE[session][kind]} → ${after[session][kind]})`);
    }
  }
});

test("every rule that shapes a spoken answer is still in the prompt", () => {
  const prompt = buildLiveInterviewPrompt(TECHNICAL, typical);
  for (const rule of [
    "first person",
    "3 to 6 sentences",
    "60 to 120 words",
    "no markdown",
    "No preamble",
    "## Key steps",
    "## Code",
    "## Explanation",
    "time and space complexity",
    "never invent",
  ]) {
    assert.ok(prompt.includes(rule), `missing rule: ${rule}`);
  }
  assert.ok(prompt.includes(TECHNICAL));
  assert.ok(prompt.includes("Acme Corp") && prompt.includes("Senior Backend Engineer"));
});

test("the live path leaves out contact details and keeps them for the other paths", () => {
  const live = buildLiveInterviewPrompt(TECHNICAL, typical);
  assert.ok(!live.includes("linkedin.com"), "LinkedIn is not needed for a spoken answer");
  assert.ok(!live.includes("Lucknow"), "location is not needed for a spoken answer");
  assert.ok(!live.includes("r@example.com") && !live.includes("9999999999"));
  assert.ok(live.includes("FinPay"), "the working facts are still there");

  const screen = buildPrompt(typical);
  assert.ok(screen.includes("linkedin.com") && screen.includes("Lucknow"), "Screen Analysis keeps the full context");
  assert.ok(buildChatPrompt("hello", typical).includes("Lucknow"));
  assert.ok(buildFollowUpPrompt("and why", typical).includes("Lucknow"));
});

test("a technical question gets the one-line facts rule, a personal one the personal rule", () => {
  const technical = buildLiveInterviewPrompt(TECHNICAL, typical);
  const personal = buildLiveInterviewPrompt(PERSONAL, typical);
  assert.ok(technical.includes("FACTS RULE: never invent"));
  assert.ok(!technical.includes("HOW TO USE THE RESUME FACTS"));
  assert.ok(personal.includes("this question is about the candidate"));
  assert.ok(personal.includes("B.Tech"), "a personal question still gets education");
  assert.ok(!technical.includes("B.Tech"), "a technical question does not need education");
  assert.ok(buildSessionContext(typical).includes("HOW TO USE THE RESUME FACTS"));
});

test("without a session the prompt is the plain spoken rules plus the question", () => {
  const prompt = buildLiveInterviewPrompt(TECHNICAL, null);
  assert.ok(prompt.startsWith("You are the candidate in a live interview."));
  assert.ok(prompt.includes(TECHNICAL));
  assert.ok(!prompt.includes("INTERVIEW CONTEXT"));
});

test("a coding answer in three labelled sections parses into three sections", () => {
  const answer = [
    "## Key steps",
    "- Use a hash map",
    "- One pass",
    "",
    "## Code",
    "```python",
    "def two_sum(nums, target):",
    "    # not a heading: ## inside a fence",
    "    return []",
    "```",
    "",
    "## Explanation",
    "Time O(n) - Space O(n).",
  ].join("\n");
  const parsed = parseAnswerSections(answer);
  assert.ok(parsed);
  assert.equal(parsed!.preamble, "");
  assert.deepEqual(parsed!.sections.map((s) => s.title), ["Key steps", "Code", "Explanation"]);
  assert.ok(parsed!.sections[1].body.includes("# not a heading"));
  assert.equal(parsed!.sections[2].body, "Time O(n) - Space O(n).");
});

test("a spoken answer without headings is not sectioned", () => {
  assert.equal(parseAnswerSections("A closure is a function that remembers its scope."), null);
  assert.equal(parseAnswerSections(""), null);
  // A heading inside a code fence is code, not a section.
  assert.equal(parseAnswerSections("```md\n## Key steps\n```"), null);
});
