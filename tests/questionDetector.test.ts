// Question detector: questions, tasks, small talk, statements and fragments,
// including the sentence-by-sentence scan, WH-inversion, the small-talk
// filter, short questions, Hinglish and other languages, the context rules
// and the "is it finished?" check.
import test from "node:test";
import assert from "node:assert/strict";
import { detectQuestion, isCompleteQuestion, isQuestion } from "../src/lib/questionDetector";

const QUESTIONS: [string, string][] = [
  ["What is the difference between a process and a thread", "wh-inversion"],
  ["Why do you want to work at this company", "wh-inversion"],
  ["How would you design a rate limiter", "wh-inversion"],
  ["Tell me about yourself", "opener"],
  ["Describe a time you disagreed with your manager", "opener"],
  ["Explain how garbage collection works in Java", "opener"],
  ["Walk me through your resume", "opener"],
  ["Can you write a function to reverse a linked list", "yes-no"],
  ["Could you tell me about your last project", "yes-no"],
  ["Have you ever worked with Kubernetes", "yes-no"],
  ["Do you have experience with React", "yes-no"],
  ["What's your notice period", "wh-inversion"],
  ["Where do you see yourself in five years", "wh-inversion"],
  ["Which project are you most proud of", "wh-inversion"],
  ["Is there anything you would like to ask us", "phrase"],
  ["So what makes you interested in this role", "wh-subject"],
  ["Any questions for me", "phrase"],
  ["That covers the basics, right", "question-mark"],
  ["Kya aapne kabhi microservices use kiya hai", "hinglish"],
  ["Aapne kaun ka project banaya hai", "hinglish"],
  ["Bataiye ki aapka experience kaisa raha", "hinglish"],
  ["Kaise karenge isko optimize", "hinglish"],
  ["Kitna experience hai aapko React mein", "hinglish"],
  ["Write a function to check if a string is a palindrome", "task"],
  ["Given a sorted array, find the target index", "task"],
  ["Implement an LRU cache", "task"],
  ["Solve this using dynamic programming", "task"],
  ["Difference between REST and GraphQL", "task"],
  ["Time complexity of quicksort", "task"],
  ["Design a URL shortener", "task"],
  ["Let's talk about your experience with SQL", "opener"],
  ["Suppose the database is down, what do you do", "wh-inversion"],
  ["Find the bug in this code", "task"],
  ["Now reverse the linked list in place", "task"],

  // The question is not the first sentence or the first word.
  ["Thanks. So what is a closure", "wh-inversion"],
  ["Good morning. How would you design a chat system", "wh-inversion"],
  ["Okay so how would you design a chat system", "wh-inversion"],
  ["There is a memory leak in this code, how would you find it", "wh-inversion"],

  // "I want to / let me / can I ask" — only when the question follows.
  ["I want to ask you about your last project", "opener"],
  ["Let me ask you about your current team", "opener"],
  ["I'd like to ask how you handled the migration", "opener"],
  ["Can I ask you something about the role", "yes-no"],

  // Short questions, with and without a question mark.
  ["Any questions", "phrase"],
  ["Anything else you want to add", "phrase"],
  ["Why not", "short-question"],
  ["How so", "short-question"],
  ["What else", "short-question"],
  ["So what", "short-question"],
  ["Then what", "short-question"],
  ["What happened", "short-question"],
  ["Describe yourself", "short-question"],
  ["Introduce yourself", "short-question"],

  // Other ways of asking.
  ["Share your experience with React", "opener"],
  ["Give us an example of a time you failed", "opener"],
  ["Let's discuss your current project", "opener"],
  ["Talk to me about your current role", "opener"],
  ["Name three design patterns you have used", "opener"],
  ["How to reverse a linked list", "wh-subject"],
  ["What about the edge cases", "wh-pattern"],
  ["Why did you leave your last job", "wh-inversion"],
  ["What experience do you have with Kubernetes", "wh-inversion"],
  ["How would you handle a production outage", "wh-inversion"],
  ["Is the array sorted", "yes-no"],
  ["Have you used Docker before", "yes-no"],
  ["Can you share your experience with React", "yes-no"],
  ["Can you show me how you would design it", "yes-no"],
  ["Would you mind sharing your experience", "yes-no"],
  ["What is your current CTC", "wh-inversion"],
  ["What are your strengths and weaknesses", "wh-inversion"],
  ["How do you handle conflict in a team", "wh-inversion"],
  ["Why should we hire you", "wh-inversion"],
  ["Where did you hear about this role", "wh-inversion"],
  ["When can you start", "wh-inversion"],
  ["Who was your manager", "wh-inversion"],
  ["Whose idea was it", "wh-inversion"],
  ["How many years of experience do you have", "wh-pattern"],
  ["How much time do you need", "wh-pattern"],
  ["What happens if the cache is full", "wh-subject"],
  ["Why not use a hash map here", "wh-subject"],
  ["What if the database goes down", "wh-pattern"],
  ["How come you left that job", "wh-subject"],
  ["What motivates you", "wh-subject"],
  ["Which approach works best", "wh-subject"],
  ["Who manages you", "wh-subject"],
  ["What keeps you motivated", "wh-subject"],
  ["The time complexity is O(n), is that right", "yes-no"],

  // Tasks whose first word is also an ordinary sentence starter.
  ["Make a class called BankAccount", "task"],
  ["Take this string and reverse it", "task"],
  ["First write the brute force solution", "task"],
  ["First sort the array then reverse it", "task"],
  ["Next, handle the edge cases", "task"],
  ["Next, merge the two sorted lists", "task"],
  ["Validate the email address", "task"],

  // Hinglish and other languages.
  ["Aapka notice period kya hai", "hinglish"],
  ["¿Qué es un closure?", "other-language"],
  ["Comment fonctionne un cache", "other-language"],
  ["Was ist der Unterschied zwischen Prozess und Thread", "other-language"],
  ["O que é polimorfismo", "other-language"],
  ["Come funziona il garbage collector", "other-language"],
  ["Hoe werkt een hash map", "other-language"],
  ["Что такое замыкание", "other-language"],
  ["Co to jest polimorfizm", "other-language"],
  ["Bu kod nasıl çalışır", "other-language"],
  ["Apa itu rekursi", "other-language"],
  ["Tại sao bạn chọn ngôn ngữ này", "other-language"],
  ["ما هو الفرق بين العملية والخيط", "other-language"],
  ["为什么使用哈希表", "other-language"],
  ["この関数の時間計算量は", "other-language"],
  ["이 코드는 어떻게 동작하나요", "other-language"],
];

const NOT_QUESTIONS: [string, string][] = [
  ["", "empty"],
  ["okay", "filler"],
  ["right", "filler"],
  ["yeah", "filler"],
  ["sure", "filler"],
  ["thanks", "filler"],
  ["got it", "filler"],
  ["okay thanks", "filler"],
  ["sounds good", "filler"],
  ["theek hai", "filler"],
  ["haan", "filler"],
  ["achha", "filler"],
  ["okay?", "filler"],
  ["why", "too-short"],
  ["what is it", "too-short"],
  ["do you know", "too-short"],
  ["I have a question about the next round", "mentions-question"],
  ["That is a good question", "mentions-question"],
  ["The question was about system design", "mentions-question"],
  ["We will move to the next question now", "mentions-question"],
  ["I worked on the payment service for three years", "statement"],
  ["My name is Rahul and I am a backend engineer", "statement"],
  ["Let me share my screen now", "small-talk"],
  ["You can see the code on the left side", "statement"],
  ["I am going to paste the error here", "statement"],
  ["So basically the service was slow", "statement"],

  // Meeting logistics.
  ["You have five minutes left, is that okay", "statement"],
  ["Can you hear me", "small-talk"],
  ["How are you", "small-talk"],
  ["Good morning. Can you hear me", "small-talk"],
  ["Is my audio okay", "small-talk"],
  ["You are muted", "small-talk"],
  ["One second, let me pull up the code", "small-talk"],
  ["Take your time", "small-talk"],

  // Statements that start like a question.
  ["What I mean is we use Kubernetes", "statement"],
  ["How it works is that the cache is warmed up", "statement"],
  ["What the team has done is move to microservices", "statement"],
  ["What customers want", "statement"],
  ["How users behave", "statement"],
  ["How changes are deployed", "topic"],
  ["Now I want to tell you about our team", "small-talk"],
  ["I think the first approach is better", "statement"],
  ["We use Kubernetes for orchestration", "statement"],
  ["First I built the API, then I moved to the frontend", "statement"],
  ["Now the database is slow", "statement"],
  ["Next is the system design round", "statement"],
  ["Let us wrap up", "topic"],

  // Announcements of a question that has not been asked yet.
  ["I have a question for you", "statement"],
  ["Next question", "statement"],
  ["Let me ask you something", "statement"],
  ["Here is a scenario", "statement"],
];

test("questions are detected", () => {
  for (const [text, reason] of QUESTIONS) {
    const v = detectQuestion(text);
    assert.equal(v.isQuestion, true, `expected a question: "${text}" (${v.reason})`);
    assert.equal(v.reason, reason, `"${text}"`);
    assert.ok(v.confidence >= 0.7 && v.confidence <= 1, `"${text}" scored ${v.confidence}`);
  }
});

test("small talk and statements are ignored", () => {
  for (const [text, reason] of NOT_QUESTIONS) {
    const v = detectQuestion(text);
    assert.equal(v.isQuestion, false, `expected no question: "${text}" (${v.reason})`);
    assert.equal(v.reason, reason, `"${text}"`);
  }
});

test("punctuation and casing do not matter", () => {
  assert.equal(isQuestion("WHAT IS A CLOSURE?"), true);
  assert.equal(isQuestion("  what   is a closure  "), true);
  assert.equal(isQuestion("what’s the time complexity"), true);
  assert.equal(isQuestion("Okay, right."), false);
});

test("at least 30 sentences are classified correctly", () => {
  const total = QUESTIONS.length + NOT_QUESTIONS.length;
  assert.ok(total >= 30, `only ${total} samples`);
  const correct =
    QUESTIONS.filter(([t]) => isQuestion(t)).length + NOT_QUESTIONS.filter(([t]) => !isQuestion(t)).length;
  assert.equal(correct, total);
});

test("a conversational lead-in in front of the question does not hide it", () => {
  for (const text of [
    "okay what is a closure",
    "yeah how did you handle that",
    "so what would you do differently",
    "right so tell me about your experience",
    "okay yeah and why did you leave",
    "alright can you walk me through it",
  ]) {
    assert.equal(isQuestion(text), true, text);
  }
  // ...but a lead-in in front of small talk is still small talk.
  for (const text of ["okay right", "yeah okay", "so yeah", "okay thanks", "right got it"]) {
    assert.equal(isQuestion(text), false, text);
  }
});

test("a WH-word without inversion is not a question on its own", () => {
  for (const text of [
    "what I mean is we use Kubernetes",
    "how the service handles the load",
    "what the team has built",
    "why the cache is invalidated",
    "what your manager expects",
  ]) {
    assert.equal(isQuestion(text), false, text);
  }
  // The same shape with an auxiliary after the WH-phrase is a question.
  for (const text of [
    "what the team has built is a queue",
    "what your manager expects from you",
  ]) {
    assert.equal(isQuestion(text), false, text);
  }
  assert.equal(isQuestion("what experience do you have with Go"), true);
  assert.equal(isQuestion("which project did you enjoy the most"), true);
});

test("a short follow-up counts right after an answer", () => {
  for (const text of ["your notice period", "what experience", "the time complexity", "your strengths"]) {
    assert.equal(detectQuestion(text).isQuestion, false, text);
    assert.equal(detectQuestion(text, { afterAnswer: true }).isQuestion, true, text);
  }
  // Poorly recognised words are not trusted, even right after an answer.
  assert.equal(detectQuestion("your notice period", { afterAnswer: true, confidence: 0.3 }).isQuestion, false);
  // A clear question is a clear question in any context.
  assert.equal(detectQuestion("how would you design a rate limiter", { afterAnswer: true }).isQuestion, true);
});

test("the first seconds of a call only accept clear questions", () => {
  assert.equal(detectQuestion("Why not", { earlyInCall: true }).isQuestion, false);
  assert.equal(detectQuestion("How so", { earlyInCall: true }).isQuestion, false);
  assert.equal(detectQuestion("Tell me about yourself", { earlyInCall: true }).isQuestion, true);
  assert.equal(detectQuestion("How would you design a rate limiter", { earlyInCall: true }).isQuestion, true);
  assert.equal(detectQuestion("What is a closure?", { earlyInCall: true }).isQuestion, true);
  // A task is a task whenever it is set.
  assert.equal(detectQuestion("Now reverse the linked list in place", { earlyInCall: true }).isQuestion, true);
  // The same strictness applies to words the speech engine is unsure about —
  // there it covers tasks as well.
  assert.equal(detectQuestion("Now reverse the linked list in place", { confidence: 0.3 }).isQuestion, false);
  assert.equal(detectQuestion("Why not", { confidence: 0.3 }).isQuestion, false);
  assert.equal(detectQuestion("How would you design a rate limiter", { confidence: 0.3 }).isQuestion, true);
  assert.equal(detectQuestion("Tell me about yourself", { confidence: 0.3 }).isQuestion, true);
});

test("finished questions are told apart from fragments", () => {
  for (const text of [
    "how would you design a rate limiter",
    "what is the difference between a process and a thread",
    "why do you want to work at this company",
    "write a function to check if a string is a palindrome",
    "what is a closure?",
    "thanks so what is a closure",
    "tell me about yourself",
    "now reverse the linked list in place",
  ]) {
    assert.equal(isCompleteQuestion(text), true, text);
  }
  for (const text of [
    "how would you",
    "tell me about",
    "your experience with",
    "how would you design a rate limiter for a",
    "what is the difference between",
    "I have a question for you",
    "here is a scenario",
    "what",
    "",
  ]) {
    assert.equal(isCompleteQuestion(text), false, text);
  }
});
