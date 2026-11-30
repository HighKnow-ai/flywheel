/**
 * The scripted agent of unattended Shaping (#2117, ADR 55). Only a session whose packet carries the
 * "Unattended Shaping" section does anything: Stage 1 and the attended session that closing it starts
 * run no step. In the Slice Stage the session posts one Round with two two-way questions and one
 * one-way question, then files two Stories that name paths and carry a size. In the Criteria Stage it writes one criterion with a Check for
 * each Story, the Story named by the key its packet shows.
 */
import type { AgentScript } from "../core";

export { AUTOPILOT_ENV as UNATTENDED_SHAPING_ENV } from "./autopilot-agent";

export const TWO_WAY = [
  {
    title: "Where the line number shows",
    question: "Should the parse error carry the line number in its message?",
    recommended: "In the message",
    because: "The reader sees it where the file fails",
  },
  {
    title: "One Story or two",
    question: "Does finding the bad line need a Story apart from reporting it?",
    recommended: "Two Stories",
    because: "Each one has its own Check",
  },
] as const;

export const ONE_WAY = {
  title: "Public error format",
  question: "Is the error text a format that scripts read?",
  recommended: "No, it is for people only",
  because: "A format that scripts read cannot change once the Epic is accepted",
} as const;

/** Each Story names the paths it touches, which the lane command reads: `infra/` is wide, the rest contained. */
export const STORIES = [
  {
    title: "Find the bad line",
    description: "The parser in src/parser/line.rs names the line it cannot read; tested in find-line.",
    size: "S",
    lane: "contained",
  },
  {
    title: "Say what went wrong",
    description: "The report in infra/report/format.rs says it in words; tested in say-error.",
    size: "M",
    lane: "wide",
  },
] as const;

export const CHECKS = ["npm test -- find-line", "npm test -- say-error"] as const;

const NOBODY = String.raw`[\s\S]*Nobody is at the screen`;
const SLICE = String.raw`This session works the second Stage, Slice into Stories${NOBODY}`;
const CRITERIA = String.raw`This session works the third Stage, Write the Acceptance criteria${NOBODY}`;

const question = (q: { title: string; question: string; recommended: string; because: string }, oneWay: boolean) => ({
  title: q.title,
  question: q.question,
  grounding: "Read the Epic's one line",
  recommended_answer: q.recommended,
  because: q.because,
  one_way: oneWay,
});

export const UNATTENDED_SHAPING_AGENT: AgentScript = [
  {
    when: SLICE,
    name: "round_post",
    arguments: {
      note: "This Round settles how the parse error is reported.",
      questions: [question(TWO_WAY[0], false), question(TWO_WAY[1], false), question(ONE_WAY, true)],
    },
  },
  ...STORIES.map((story) => ({
    when: SLICE,
    name: "propose_story",
    arguments: { title: story.title, description: story.description, size: story.size },
  })),
  ...STORIES.map((story, i) => ({
    when: CRITERIA,
    name: "propose_criterion",
    arguments: {
      story: String.raw`{{prompt:\n- ([A-Z]+-\d+) ${story.title}}}`,
      statement: `${story.title} is tested`,
      check: CHECKS[i],
    },
  })),
];
