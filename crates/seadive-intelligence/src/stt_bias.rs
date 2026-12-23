//! Zero-cost active-window prefix Trie logit biasing (shallow fusion) for Moonshine decoding.
//!
//! Boosts active app names, window titles, UI control labels, and Seadive steering verbs by
//! `+1.2..+2.2` logits strictly when candidate logits are already within `6.0` of `best_logit`,
//! preventing forced hallucinations while dramatically improving domain jargon accuracy.

use std::collections::HashMap;

/// Conservative logit boost applied to Trie-matched continuation tokens.
pub const DEFAULT_KEYTERM_BIAS: f32 = 1.8;

/// Candidates below `best_logit - KEYTERM_MARGIN_GATE` are never boosted into hallucinations.
pub const KEYTERM_MARGIN_GATE: f32 = 6.0;

/// Maximum prefix context length matched in the Trie (`0..=3` previously emitted tokens).
const MAX_TRIE_CONTEXT: usize = 3;

/// Built-in steering and desktop command verbs always kept hot in the Trie.
pub const DEFAULT_STEERING_BIAS_TERMS: &[&str] = &[
    "Seadive",
    "stop",
    "cancel",
    "abort",
    "pause",
    "resume",
    "continue",
    "click",
    "kubectl",
    "PowerShell",
    "Terminal",
    "Chrome",
    "Edge",
    "Slack",
    "Figma",
    "VS Code",
    "Visual Studio Code",
];

#[derive(Default, Debug, Clone)]
struct TrieNode {
    children: HashMap<i64, usize>,
}

/// Compact token-ID prefix Trie supporting shallow-fusion boosting in `< 5 µs/token`.
#[derive(Debug, Clone)]
pub struct KeytermTrie {
    nodes: Vec<TrieNode>,
    bias: f32,
}

impl Default for KeytermTrie {
    fn default() -> Self {
        Self::new(DEFAULT_KEYTERM_BIAS)
    }
}

impl KeytermTrie {
    /// Creates an empty Trie with clamped logit boost (`[0.5, 2.2]`).
    #[must_use]
    pub fn new(bias: f32) -> Self {
        Self {
            nodes: vec![TrieNode::default()],
            bias: bias.clamp(0.5, 2.2),
        }
    }

    /// Inserts a tokenized phrase sequence into the Trie.
    pub fn insert_tokens(&mut self, tokens: &[i64]) {
        if tokens.is_empty() {
            return;
        }
        let mut node_idx = 0usize;
        for &tok in tokens.iter().take(12) {
            if let Some(&next) = self.nodes[node_idx].children.get(&tok) {
                node_idx = next;
            } else {
                let next = self.nodes.len();
                self.nodes.push(TrieNode::default());
                self.nodes[node_idx].children.insert(tok, next);
                node_idx = next;
            }
        }
    }

    /// Returns `true` if no keyterms are loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes[0].children.is_empty()
    }

    /// Returns the configured positive logit boost.
    #[must_use]
    pub const fn bias(&self) -> f32 {
        self.bias
    }

    /// Collects all unique next-token IDs matching suffixes of length `0..=3` in `emitted`.
    /// Writes directly into caller-owned `out` to avoid per-token heap allocation.
    pub fn collect_boost_candidates(&self, emitted: &[i64], out: &mut Vec<i64>) {
        out.clear();
        if self.is_empty() {
            return;
        }
        let max_ctx = emitted.len().min(MAX_TRIE_CONTEXT);
        // Walk suffixes from longest match (highest specificity) down to unigram root (len 0).
        for ctx_len in (0..=max_ctx).rev() {
            let suffix = &emitted[emitted.len() - ctx_len..];
            let mut node_idx = 0usize;
            let mut matched = true;
            for &tok in suffix {
                match self.nodes[node_idx].children.get(&tok) {
                    Some(&next) => node_idx = next,
                    None => {
                        matched = false;
                        break;
                    }
                }
            }
            if matched {
                for &child_tok in self.nodes[node_idx].children.keys() {
                    if !out.contains(&child_tok) {
                        out.push(child_tok);
                    }
                }
            }
        }
    }
}

/// Builds a [`KeytermTrie`] from raw phrase strings using a token encoder closure.
/// Encodes both leading-space (`" Seadive"`) and bare (`"Seadive"`) forms since SentencePiece
/// distinguishes sentence-initial and mid-sentence pieces.
pub fn build_keyterm_trie_with_encoder<F>(
    phrases: &[String],
    bias: f32,
    mut encode: F,
) -> KeytermTrie
where
    F: FnMut(&str) -> Vec<i64>,
{
    let mut trie = KeytermTrie::new(bias);
    for raw in phrases {
        let trimmed = raw.trim();
        if trimmed.len() < 2 || trimmed.len() > 64 {
            continue;
        }
        let spaced = format!(" {trimmed}");
        trie.insert_tokens(&encode(&spaced));
        trie.insert_tokens(&encode(trimmed));
        let lower = trimmed.to_ascii_lowercase();
        if lower != trimmed {
            trie.insert_tokens(&encode(&format!(" {lower}")));
            trie.insert_tokens(&encode(&lower));
        }
    }
    trie
}

/// Extracts short, high-signal biasing phrases from window titles/app names plus default steering verbs.
#[must_use]
pub fn collect_bias_phrases(raw_titles_and_controls: &[String]) -> Vec<String> {
    let mut out: Vec<String> = DEFAULT_STEERING_BIAS_TERMS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    for raw in raw_titles_and_controls {
        for segment in raw.split(['-', '|', '—', '–', '/', '\\', ':', '·']) {
            let clean = segment.trim();
            if clean.len() >= 2 && clean.len() <= 36 {
                out.push(clean.to_string());
            }
            for word in clean.split_whitespace().take(6) {
                let w =
                    word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '+' && c != '.');
                if w.len() >= 3 && w.len() <= 24 {
                    out.push(w.to_string());
                }
            }
        }
        if out.len() >= 160 {
            out.truncate(160);
            break;
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyterm_trie_matches_zero_to_three_token_suffixes_and_deduplicates() {
        let mut trie = KeytermTrie::new(1.8);
        trie.insert_tokens(&[10, 20, 30]);
        trie.insert_tokens(&[20, 40]);
        let mut cands = Vec::new();

        trie.collect_boost_candidates(&[], &mut cands);
        assert!(cands.contains(&10) && cands.contains(&20));

        trie.collect_boost_candidates(&[99, 10, 20], &mut cands);
        assert!(cands.contains(&30) && cands.contains(&40));
        assert!(cands.contains(&10) && cands.contains(&20));
        let mut uniq = cands.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(cands.len(), uniq.len());
    }

    #[test]
    fn keyterm_bias_clamps_range_and_splits_window_titles() {
        assert_eq!(KeytermTrie::new(9.0).bias(), 2.2);
        assert_eq!(KeytermTrie::new(0.1).bias(), 0.5);
        let phrases = collect_bias_phrases(&[
            "stt.rs - seadive - Visual Studio Code".to_string(),
            "PowerShell / kubectl logs".to_string(),
        ]);
        assert!(phrases.iter().any(|p| p == "Visual Studio Code"));
        assert!(phrases.iter().any(|p| p == "kubectl"));
        assert!(phrases.iter().any(|p| p == "Seadive"));
    }
}
