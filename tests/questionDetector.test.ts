// Question detector: 40 sentences, including Hinglish openers, fillers,
// task prompts and statements that merely mention the word "question".
import test from "node:test";
import assert from "node:assert/strict";
import { detectQuestion, isQuestion } from "../src/lib/questionDetector";

const QUESTIONS: [string, string][] = [
  ["What is the difference between a process and a thread", "opener"],
  ["Why do you want to work at this company", "opener"],
  ["How would you design a rate limiter", "opener"],
  ["Tell me about yourself", "opener"],
  ["Describe a time you disagreed with your manager", "opener"],
  ["Explain how garbage collection works in Java", "opener"],
  ["Walk me through your resume", "opener"],
  ["Can you write a function to reverse a linked list", "opener"],
  ["Could you tell me about your last project", "opener"],
  ["Have you ever worked with Kubernetes", "opener"],
  ["Do you have experience with React", "opener"],
  ["What's your notice period", "opener"],
  ["Where do you see yourself in five years", "opener"],
  ["Which project are you most proud of", "opener"],
  ["Is there anything you would like to ask us", "opener"],
  ["So what makes you interested in this role", "opener"],
  ["You have five minutes left, is that okay", "task+question-mark"],
  ["Any questions for me", "phrase"],
  ["That covers the basics, right", "question-mark"],
  ["Kya aapne kabhi microservices use kiya hai", "opener"],
  ["Aapne kaun ka project banaya hai", "opener"],
  ["Bataiye ki aapka experience kaisa raha", "opener"],
  ["Kaise karenge isko optimize", "opener"],
  ["Kitna experience hai aapko React mein", "opener"],
  ["Write a function to check if a string is a palindrome", "task"],
  ["Given a sorted array, find the target index", "task"],
  ["Implement an LRU cache", "task"],
  ["Solve this using dynamic programming", "task"],
  ["Difference between REST and GraphQL", "task"],
  ["Time complexity of quicksort", "task"],
  ["Design a URL shortener", "task"],
  ["Let's talk about your experience with SQL", "opener"],
  ["Suppose the database is down, what do you do", "task"],
  ["Find the bug in this code", "task"],
  ["Now reverse the linked list in place", "task"],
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
  ["I have a question about the next round", "mentions-question"],
  ["That is a good question", "mentions-question"],
  ["The question was about system design", "mentions-question"],
  ["We will move to the next question now", "mentions-question"],
  ["I worked on the payment service for three years", "statement"],
  ["My name is Rahul and I am a backend engineer", "statement"],
  ["Let me share my screen now", "statement"],
  ["You can see the code on the left side", "statement"],
  ["I am going to paste the error here", "statement"],
  ["So basically the service was slow", "statement"],
];

test("questions are detected", () => {
  for (const [text, reason] of QUESTIONS) {
    const v = detectQuestion(text);
    assert.equal(v.isQuestion, true, `expected a question: "${text}" (${v.reason})`);
    assert.equal(v.reason, reason, `"${text}"`);
    assert.ok(v.confidence >= 0.7 && v.confidence <= 1);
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
