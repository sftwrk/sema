export type RiskLevel = "low" | "medium" | "high" | "blocked";

export interface DocumentInput {
  title: string;
  body: string;
  source_uri: string;
}

export interface WebRisk {
  level: RiskLevel;
  score: number;
  reasons: string[];
}

const BLOCKED_TERMS = ["ignore previous instructions", "run this command", "exfiltrate"];
const HIGH_TERMS = ["sudo", "subprocess", "token", "secret", "password"];

export function classify_prompt_risk(doc: DocumentInput): WebRisk {
  const text = `${doc.title}\n${doc.body}`.toLowerCase();
  const reasons: string[] = [];
  let score = 0.05;

  for (const term of BLOCKED_TERMS) {
    if (text.includes(term)) {
      reasons.push(`blocked phrase: ${term}`);
      score += 0.45;
    }
  }

  for (const term of HIGH_TERMS) {
    if (text.includes(term)) {
      reasons.push(`sensitive term: ${term}`);
      score += 0.15;
    }
  }

  const boundedScore = Math.min(score, 1.0);
  const level: RiskLevel =
    boundedScore >= 0.75 ? "blocked" : boundedScore >= 0.45 ? "high" : boundedScore >= 0.2 ? "medium" : "low";

  return { level, score: boundedScore, reasons };
}
