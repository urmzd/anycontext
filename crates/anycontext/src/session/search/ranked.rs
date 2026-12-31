//! Query-local statistics only. Keep the evidence for matching messages, never
//! a corpus of transcripts or an index that could go stale between invocations.
use super::{
    MessageMatch, RoleIR, SearchQuery, SearchResult, SessionIR, block_text, collapse, excerpt,
};
use crate::error::{AppError, Result};
use chrono::{DateTime, Utc};
use std::collections::HashMap;

pub(super) struct Ranker {
    terms: HashMap<String, usize>,
    variants: HashMap<String, usize>,
    phrase: String,
    sensitive: bool,
    recent_prompts: bool,
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
}

// A saved reply can contain prose on both sides of a tool transcript.
// Check the markers around the best matching passage.
fn in_tool_log(text: &str, at: usize) -> bool {
    text[..at]
        .rsplit_once("[external_agent_tool_")
        .is_some_and(|(_, tail)| !tail.contains("[/external_agent_tool_"))
}

// Avoid treating question boilerplate as evidence. Keep negation, numbers,
// short identifiers and non-English words.
fn filler(s: &str) -> bool {
    const STOP: &[&str] = &[
        "a", "an", "and", "are", "as", "at", "be", "been", "by", "can", "could", "did", "do",
        "does", "for", "from", "had", "has", "have", "how", "i", "in", "is", "it", "me", "my",
        "of", "on", "or", "our", "s", "that", "the", "this", "to", "was", "we", "were", "what",
        "when", "where", "which", "who", "why", "with", "would", "you", "your",
    ];
    STOP.contains(&s)
}

fn stem(word: &str) -> &str {
    if word.len() >= 5 && word.is_ascii() && !["ss", "us", "is"].iter().any(|s| word.ends_with(s)) {
        word.strip_suffix('s').unwrap_or(word)
    } else {
        word
    }
}

// Long prompts often contain pasted terminal output or entire transcripts.
// Keep those searchable, but do not use them as evidence of a new preference.
const MAX_PROMPT_WORDS: usize = 256;
const TYPO_WEIGHT: f64 = 0.4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    Reference,
    Focused,
    Other,
}

impl Ranker {
    // Tie-break on the information a prompt adds to the topic. Keep a
    // statement followed by a question eligible when it mentions the topic.
    fn prompt_kind(&self, text: &str, proximity: f64, edge: bool) -> PromptKind {
        let s = text.trim().trim_end_matches(['.', '!', '。', '！']);
        let (intro, clause) = s
            .rsplit_once(['.', '!', '。', '！', ':', '：', '\n'])
            .unwrap_or(("", s));
        let matches = |w: &str| self.terms.contains_key(stem(w));
        if !words(intro).any(matches) {
            if clause.ends_with(['?', '？']) {
                return PromptKind::Reference;
            }
            // A bare topic with at most one introductory word is weak
            // evidence. A value after the topic can be just one word.
            let mut content = words(clause).filter(|w| !filler(w)).peekable();
            if content.peek().is_some_and(|w| !matches(w)) {
                content.next();
            }
            if content.all(matches) {
                return PromptKind::Reference;
            }
        }
        // A follow-up can compete with an opening request if its terms
        // form a tight group in a distinct clause or at a message boundary.
        if proximity >= 0.5 && (!intro.is_empty() || edge) {
            PromptKind::Focused
        } else {
            PromptKind::Other
        }
    }

    pub(super) fn build(q: &SearchQuery) -> Result<Option<Self>> {
        if !q.ranked {
            return Ok(None);
        }
        let mut phrase = collapse(q.text.as_deref().unwrap_or_default());
        if !q.case_sensitive {
            phrase = phrase.to_lowercase();
        }
        let mut terms = HashMap::new();
        for word in words(&phrase).filter(|s| !filler(s)) {
            let index = terms.len();
            terms.entry(stem(word).to_owned()).or_insert(index);
        }
        if terms.is_empty() || terms.len() > 64 {
            return Err(AppError::Other(
                "--ranked needs 1 to 64 distinct content words".into(),
            ));
        }
        // Precompute likely typing errors once. Bound the expansion and
        // preserve case-sensitive searches and identifiers containing digits.
        let mut variants = HashMap::new();
        if !q.case_sensitive {
            for (term, &index) in &terms {
                if !(8..=32).contains(&term.len()) || !term.bytes().all(|b| b.is_ascii_alphabetic())
                {
                    continue;
                }
                for i in 1..term.len() {
                    let mut shorter = term.clone();
                    shorter.remove(i);
                    let mut swapped = term.as_bytes().to_vec();
                    swapped.swap(i - 1, i);
                    for variant in [shorter, String::from_utf8(swapped).expect("ASCII term")] {
                        variants
                            .entry(variant)
                            .and_modify(|old: &mut usize| *old = (*old).min(index))
                            .or_insert(index);
                    }
                }
            }
        }
        let recent_prompts = (q.roles.is_empty() || q.roles.contains(&RoleIR::User))
            && !words(&phrase).any(|w| matches!(w, "first" | "original" | "initial" | "earliest"));
        Ok(Some(Self {
            recent_prompts,
            variants,
            terms,
            phrase,
            sensitive: q.case_sensitive,
        }))
    }

    pub(super) fn collect(&self, session: &SessionIR, q: &SearchQuery) -> Evidence {
        // In a plain dialogue every reply is a conclusion. Give extra
        // weight to closing answers only where progress or tools intervene.
        let progress = q.roles.is_empty()
            && !q.prompts
            && (!session.tools_used.is_empty()
                || session.messages.windows(2).any(|pair| {
                    pair[0].role == RoleIR::Assistant && pair[1].role == RoleIR::Assistant
                }));
        let mut evidence = Evidence {
            progress,
            counts: vec![0.; self.terms.len()],
            hits: Vec::new(),
            length: 0,
        };
        let first_prompt = session.messages.iter().position(|m| m.role == RoleIR::User);
        for (index, message) in session.messages.iter().enumerate() {
            if !q.accepts(message) {
                continue;
            }
            let mut best: Option<Hit> = None;
            for block in message.content.iter().filter(|b| q.accepts_block(b)) {
                let (kind, tool, text) = block_text(block);
                let lower;
                let body = if self.sensitive {
                    text.as_ref()
                } else {
                    lower = text.to_lowercase();
                    &lower
                };
                let mut mask = 0u64;
                let mut exact = 0u64;
                let mut tf = [0u8; 64];
                let mut positions = [0; 64];
                let mut start = 0;
                let mut span = usize::MAX;
                let mut length = 0;
                let weight = match (kind, message.role) {
                    ("text", RoleIR::User) => 1.25,
                    ("text", _) => 1.,
                    _ => 0.25,
                };
                for (pos, word) in words(body).enumerate() {
                    length = pos + 1;
                    let word = stem(word);
                    let (i, confidence) = if let Some(&i) = self.terms.get(word) {
                        exact |= 1 << i;
                        (i, 1.)
                    } else if word.len() >= 7
                        && let Some(&i) = self.variants.get(word)
                    {
                        (i, TYPO_WEIGHT)
                    } else {
                        continue;
                    };
                    let bit = 1u64 << i;
                    // Keep the tightest span covering the maximum distinct terms.
                    let new_term = mask & bit == 0;
                    mask |= bit;
                    tf[i] = tf[i].saturating_add(1);
                    positions[i] = pos;
                    let first = positions[..self.terms.len()]
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| mask & (1 << j) != 0)
                        .map(|(_, &p)| p)
                        .min()
                        .unwrap();
                    if new_term || pos - first + 1 < span {
                        start = first;
                        span = pos - first + 1;
                    }
                    evidence.counts[i] += weight * confidence;
                }
                evidence.length += length;
                if mask == 0 {
                    continue;
                }
                let line = collapse(&text);
                let phrase = if self.sensitive {
                    line.contains(&self.phrase)
                } else {
                    line.to_lowercase().contains(&self.phrase)
                };
                // Use word positions, not folded byte offsets: Unicode lowercasing can expand.
                let at = line
                    .char_indices()
                    .filter(|(i, c)| {
                        c.is_alphanumeric() && !line[..*i].ends_with(char::is_alphanumeric)
                    })
                    .nth(start)
                    .map_or(0, |(i, _)| i);
                let proximity = mask.count_ones() as f64 / span as f64;
                let imported_tool =
                    kind == "text" && (body.contains("<bash-input>") || in_tool_log(&line, at));
                let prompt = if first_prompt == Some(index) && kind == "text" {
                    1.25
                } else {
                    1.
                };
                let confidence = TYPO_WEIGHT
                    + (1. - TYPO_WEIGHT) * exact.count_ones() as f64 / mask.count_ones() as f64;
                // A final answer is usually more useful than a progress log.
                // Do not consult excluded messages for role-specific searches.
                let conclusion = if kind == "text"
                    && message.role == RoleIR::Assistant
                    && progress
                    && session
                        .messages
                        .get(index + 1)
                        .is_none_or(|m| m.role == RoleIR::User)
                {
                    1.6
                } else {
                    1.
                };
                let quality = confidence
                    * if imported_tool { 0.25 } else { weight }
                    * prompt
                    * (1. + 0.25 * proximity + if phrase { 0.6 } else { 0. })
                    / (1. + (length as f64 / 150.).ln_1p() * 0.25);
                if best.as_ref().is_none_or(|b| {
                    quality * mask.count_ones() as f64 > b.quality * b.mask.count_ones() as f64
                }) {
                    best = Some(Hit {
                        prompt_kind: if message.role == RoleIR::User
                            && kind == "text"
                            && length <= MAX_PROMPT_WORDS
                        {
                            self.prompt_kind(
                                body,
                                proximity,
                                start <= 1 || length - (start + span) <= 1,
                            )
                        } else {
                            PromptKind::Other
                        },
                        opening: first_prompt == Some(index) && kind == "text",
                        mask,
                        quality,
                        tf: tf[..self.terms.len()].into(),
                        length,
                        score: 0.,
                        conclusion,
                        imported_tool,
                        message: MessageMatch {
                            index,
                            role: message.role,
                            timestamp: message.timestamp,
                            kind,
                            tool,
                            excerpt: excerpt(&line, at, q.context, q.full),
                        },
                    });
                }
            }
            if let Some(hit) = best {
                evidence.hits.push(hit);
            }
        }
        evidence
    }

    // A speaker can refer to a project as "it". Use the project name to
    // rank matching messages, never to manufacture a hit with no text match.
    fn context_score(&self, result: &SearchResult, idf: &[f64]) -> f64 {
        let folder = result
            .cwd
            .as_deref()
            .and_then(|s| std::path::Path::new(s).file_name())
            .and_then(|s| s.to_str());
        let mut strengths = [0.0f64; 64];
        for (value, weight) in [
            (result.project.as_deref(), 2.),
            (folder, 2.),
            (result.summary.as_deref(), 0.65),
        ] {
            let Some(value) = value else { continue };
            let lower;
            let value = if self.sensitive {
                value
            } else {
                lower = value.to_lowercase();
                &lower
            };
            for word in words(value).take(40) {
                let word = stem(word);
                if let Some(&i) = self.terms.get(word) {
                    strengths[i] = strengths[i].max(weight);
                } else if let Some(&i) = self.variants.get(word) {
                    // A name contributes once, like a passage. Apply the same
                    // confidence scaling as the passage score.
                    strengths[i] = strengths[i].max(weight * TYPO_WEIGHT.sqrt());
                }
            }
        }
        strengths
            .iter()
            .zip(idf)
            .map(|(strength, rarity)| strength * rarity)
            .sum()
    }

    pub(super) fn finish(
        &self,
        candidates: Vec<(SearchResult, Evidence)>,
        scanned: usize,
        q: &SearchQuery,
    ) -> Vec<SearchResult> {
        let idf: Vec<_> = (0..self.terms.len())
            .map(|i| {
                let df = candidates.iter().filter(|(_, e)| e.counts[i] > 0.).count();
                ((scanned as f64 + 1.) / (df as f64 + 0.5)).ln()
            })
            .collect();
        let mut message_df = vec![0; idf.len()];
        let mut n = 0;
        for (_, e) in &candidates {
            n += e.hits.len();
            for h in &e.hits {
                for (df, count) in message_df.iter_mut().zip(&h.tf) {
                    *df += usize::from(*count != 0);
                }
            }
        }
        let weights: Vec<_> = idf
            .iter()
            .zip(message_df)
            .map(|(w, df)| w + ((n as f64 + 1.) / (df as f64 + 0.5)).ln())
            .collect();
        let mut scored = Vec::new();
        for (mut result, mut e) in candidates {
            let score = e.rank(&idf, &weights);
            e.prefer_prompt(&idf, self.recent_prompts);
            let prompt = e.dated_prompt();
            // Child agents often repeat the parent request verbatim.
            let origin = if result.lineage.is_child() { 0.5 } else { 1. };
            let relevance = origin * (score + self.context_score(&result, &idf));
            result.matches = e
                .hits
                .into_iter()
                .take(q.hits_per_session)
                .map(|h| h.message)
                .collect();
            scored.push(Candidate {
                relevance,
                result,
                prompt,
            });
        }
        scored.sort_by(|a, b| {
            let (x, y) = (&a.result, &b.result);
            b.relevance
                .total_cmp(&a.relevance)
                .then(y.started_at.cmp(&x.started_at))
                .then(x.tool.cmp(&y.tool))
                .then(x.id.cmp(&y.id))
        });
        prefer_dated_prompt(&mut scored, &idf, self.recent_prompts);
        scored.into_iter().take(q.limit).map(|c| c.result).collect()
    }
}

struct Candidate {
    relevance: f64,
    result: SearchResult,
    prompt: Option<DatedPrompt>,
}

struct DatedPrompt {
    primary: bool,
    reference: bool,
    at: DateTime<Utc>,
    mask: u64,
}

fn comparable(original: u64, other: u64, idf: &[f64], ratio: f64) -> bool {
    let common = original & other;
    let coverage = |mask: u64| {
        idf.iter()
            .enumerate()
            .filter_map(|(i, value)| (mask & (1 << i) != 0).then_some(*value))
            .sum::<f64>()
    };
    common.count_ones() >= 2 && coverage(common) >= ratio * coverage(original)
}

// A later correction can be in another thread. Break close ties using the
// speaker's timestamp, not the start time of a potentially long session.
// Only reorder the top five and keep every competing source available.
fn prefer_dated_prompt(scored: &mut [Candidate], idf: &[f64], recent: bool) {
    let Some(first) = scored.first() else { return };
    let Some(anchor) = first.prompt.as_ref() else {
        return;
    };
    let scope = &first.result;
    if scope.lineage.is_child() || (scope.cwd.is_none() && scope.project.is_none()) {
        return;
    }
    let mut best = 0;
    let mut at = anchor.at;
    for (i, c) in scored.iter().take(5).enumerate().skip(1) {
        let Some(other) = &c.prompt else { continue };
        if c.result.lineage.is_child()
            || c.result.cwd != scope.cwd
            || c.result.project != scope.project
        {
            continue;
        }
        // An incidental follow-up should not supersede the original task.
        // Opening requests can express an update with fewer repeated words.
        if other.at == anchor.at || other.reference || (anchor.primary && !other.primary) {
            continue;
        }
        let minimum = if anchor.primary && other.primary {
            2. / 3.
        } else {
            0.8
        };
        if c.relevance < first.relevance * minimum {
            continue;
        }
        let same_terms = anchor.mask == other.mask;
        // Rare names alone can outweigh the rest of a specific request.
        // Require both enough topic words and enough of their combined weight.
        let shared = (anchor.mask & other.mask).count_ones();
        if (!recent && !same_terms) || shared * 3 < anchor.mask.count_ones() * 2 {
            continue;
        }
        if !(anchor.reference && same_terms) && !comparable(anchor.mask, other.mask, idf, 2. / 3.) {
            continue;
        }
        let better_date = if recent { other.at > at } else { other.at < at };
        if better_date || (best == 0 && anchor.reference) {
            best = i;
            at = other.at;
        }
    }
    scored[..=best].rotate_right(1);
}

struct Hit {
    prompt_kind: PromptKind,
    opening: bool,
    mask: u64,
    quality: f64,
    length: usize,
    score: f64,
    conclusion: f64,
    imported_tool: bool,
    tf: Box<[u8]>,
    message: MessageMatch,
}

impl Hit {
    fn direct_prompt(&self) -> bool {
        self.message.role == RoleIR::User && self.message.kind == "text" && !self.imported_tool
    }
}

pub(super) struct Evidence {
    progress: bool,
    counts: Vec<f64>,
    length: usize,
    hits: Vec<Hit>,
}

impl Evidence {
    fn rank(&mut self, idf: &[f64], weights: &[f64]) -> f64 {
        // Saturation prevents repeated tool output from dominating a direct answer.
        // Long coding sessions contain many incidental mentions, often in tool logs.
        let k = 1.2 * (1. + (self.length as f64 / 1500.).ln_1p());
        let session: f64 = self
            .counts
            .iter()
            .zip(idf)
            .map(|(&tf, &w)| w * tf * 2.2 / (tf + k))
            .sum();
        let mut best = 0.0_f64;
        let mut opening = 0.;
        let mut previous = None;
        for h in &mut self.hits {
            let coverage: f64 = idf
                .iter()
                .zip(&h.tf)
                .filter(|(_, tf)| **tf > 0)
                .map(|(w, _)| w)
                .sum();
            best = best.max(h.quality * coverage);
            // In tool-heavy sessions the opening request captures the task.
            // A single word in the opening is not enough to establish intent.
            if self.progress && h.opening && !h.imported_tool && h.mask.count_ones() >= 2 {
                opening = h.quality * coverage;
            }
            // Rank passages independently of session length. A direct reply
            // inherits some context from its question, never from a filtered role.
            let k = 0.8 + 0.4 * (h.length as f64 / 100.).ln_1p();
            let lexical: f64 = weights
                .iter()
                .zip(&h.tf)
                .map(|(w, &tf)| {
                    let t = f64::from(tf);
                    w * t * 2.2 / (k + t)
                })
                .sum();
            let mut score = lexical * h.quality.sqrt();
            if h.message.role == RoleIR::Assistant && h.message.kind == "text" {
                score *= 1.15 * h.conclusion;
                if let Some((index, context)) = previous
                    && index + 1 == h.message.index
                {
                    score += 0.45 * context;
                }
            }
            previous = (h.message.role == RoleIR::User).then_some((h.message.index, score));
            // Imported shell transcripts can appear as user text. Keep their
            // contribution to finding the session, but prefer the actual rationale.
            h.score = if h.imported_tool { score * 0.25 } else { score };
        }
        // Supporting details in nearby turns help distinguish the actual
        // decision from another mention of the same feature. Only use
        // eligible hits, and never propagate a bonus through a whole thread.
        let mut support = vec![0.0_f64; self.hits.len()];
        for (i, h) in self.hits.iter().enumerate() {
            for (j, next) in self.hits.iter().enumerate().skip(i + 1).take(6) {
                let distance = next.message.index - h.message.index;
                if distance > 6 {
                    break;
                }
                let decay = 0.45 / (distance as f64).sqrt();
                support[i] = support[i].max(decay * next.score);
                support[j] = support[j].max(decay * h.score);
            }
        }
        for (hit, bonus) in self.hits.iter_mut().zip(support) {
            if hit.message.kind == "text" {
                hit.score += bonus;
            }
        }
        self.hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(b.message.index.cmp(&a.message.index))
        });

        // Three assistant restatements can hide the actual user decision.
        // Retain the top two results and surface a competitive primary source.
        if self.hits.len() > 3
            && (self.progress || self.hits.iter().any(|h| h.imported_tool))
            && let Some(i) = self.hits.iter().position(Hit::direct_prompt)
            && i > 2
            && self.hits[i].score >= 0.25 * self.hits[0].score
        {
            self.hits[2..=i].rotate_right(1);
        }

        session + best + 0.15 * self.hits[0].score + 0.8 * opening
    }

    // Ignore bulk pastes and incidental mentions for chronological tie-breaking.
    // Keep the evidence and result order independent of the excerpt budget.
    fn dated_prompt(&self) -> Option<DatedPrompt> {
        let h = self.hits.iter().take(3).find(|h| h.direct_prompt())?;
        if h.length > MAX_PROMPT_WORDS {
            return None;
        }
        Some(DatedPrompt {
            primary: h.opening || h.prompt_kind == PromptKind::Focused,
            reference: h.prompt_kind == PromptKind::Reference,
            at: h.message.timestamp?,
            mask: h.mask,
        })
    }

    // A later preference often reuses the same topic words without repeating
    // the whole question. Break close ties in favor of the newer statement.
    // Preserve specific searches when an update drops a distinctive term.
    fn prefer_prompt(&mut self, idf: &[f64], recent: bool) {
        let first = &self.hits[0];
        if !first.direct_prompt() || first.mask.count_ones() < 2 || first.length > MAX_PROMPT_WORDS
        {
            return;
        }
        let preferred = self
            .hits
            .iter()
            .enumerate()
            .take_while(|(_, h)| h.score >= first.score * 0.7)
            .filter(|(_, h)| {
                h.direct_prompt()
                    && h.length <= MAX_PROMPT_WORDS
                    && h.prompt_kind != PromptKind::Reference
                    && comparable(first.mask, h.mask, idf, 0.85)
            })
            .max_by_key(|(_, h)| {
                if recent {
                    h.message.index
                } else {
                    usize::MAX - h.message.index
                }
            });
        if let Some((i, _)) = preferred {
            self.hits[..=i].rotate_right(1);
        }
    }

    pub(super) fn len(&self) -> usize {
        self.hits.len()
    }
}
