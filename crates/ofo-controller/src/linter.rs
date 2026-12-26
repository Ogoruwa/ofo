//! Phonetic and short-phrase trigger linter (`lint_trigger_phrase`).
//!
//! Warns on 1-syllable triggers, weak wake phrases, shadowed safety keywords, and exact or
//! phonetic collisions with `ofo-catalog` phrases, paired Peer names, and existing triggers.

use std::collections::HashSet;

use ofo_catalog::BUILTIN_CAPABILITIES;

use crate::directory::{PeerDirectory, normalize_name};

/// Kind of user-configured voice/text trigger being validated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKind {
    Alias,
    Macro,
    WakePhrase,
}

/// Severity of a trigger lint finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LintSeverity {
    Warning,
    Error,
}

/// Category of trigger lint finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LintWarningKind {
    EmptyPhrase,
    ShadowedSafetyKeyword,
    SingleSyllable,
    WeakWakePhrase,
    CatalogCollision,
    PhoneticCatalogCollision,
    PeerCollision,
    PhoneticPeerCollision,
    ExistingTriggerCollision,
}

/// Single diagnostic produced by [`lint_trigger_phrase`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintWarning {
    pub severity: LintSeverity,
    pub kind: LintWarningKind,
    pub collided_with: Option<String>,
    pub message: String,
}

/// Full report returned by [`lint_trigger_phrase`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerLintReport {
    pub normalized_phrase: String,
    pub word_count: usize,
    pub syllable_count: usize,
    pub warnings: Vec<LintWarning>,
}

impl TriggerLintReport {
    pub fn is_clean(&self) -> bool {
        self.warnings.is_empty()
    }

    pub fn has_blocking_errors(&self) -> bool {
        self.warnings
            .iter()
            .any(|w| w.severity == LintSeverity::Error)
    }
}

const UNSHADOWABLE_SAFETY_KEYWORDS: &[&str] = &[
    "cancel",
    "cancel command",
    "cancel action",
    "halt",
    "kill",
    "stop",
    "abort",
    "yes",
    "no",
    "confirm",
    "confirmed",
    "proceed",
    "approve",
    "deny",
    "reject",
    "never mind",
    "nevermind",
    "stop remote control",
    "kill remote control",
    "halt remote control",
];

const BUILTIN_SHORTHAND_PHRASES: &[&str] = &[
    "mute",
    "unmute",
    "shut down",
    "shutdown",
    "power off",
    "restart",
    "reboot",
    "suspend",
    "sleep",
    "lock",
    "battery",
    "status",
    "pause",
    "resume",
    "next",
    "previous",
    "apps",
    "ring",
];

/// Evaluates a candidate trigger phrase before saving an alias, macro, or wake phrase.
pub fn lint_trigger_phrase(
    phrase: &str,
    kind: TriggerKind,
    directory: &PeerDirectory,
    existing_triggers: &[&str],
) -> TriggerLintReport {
    let normalized = normalize_phrase(phrase);
    let words: Vec<&str> = normalized.split_whitespace().collect();
    let word_count = words.len();
    let syllable_count = count_syllables(&normalized);
    let mut warnings = Vec::new();

    if normalized.is_empty() {
        warnings.push(LintWarning {
            severity: LintSeverity::Error,
            kind: LintWarningKind::EmptyPhrase,
            collided_with: None,
            message: "Trigger phrase cannot be empty.".to_owned(),
        });
        return TriggerLintReport {
            normalized_phrase: normalized,
            word_count,
            syllable_count,
            warnings,
        };
    }

    if UNSHADOWABLE_SAFETY_KEYWORDS.contains(&normalized.as_str()) {
        warnings.push(LintWarning {
            severity: LintSeverity::Error,
            kind: LintWarningKind::ShadowedSafetyKeyword,
            collided_with: Some(normalized.clone()),
            message: format!(
                "\"{normalized}\" is a reserved safety or confirmation reply and cannot be shadowed."
            ),
        });
    }

    if syllable_count <= 1 {
        warnings.push(LintWarning {
            severity: LintSeverity::Warning,
            kind: LintWarningKind::SingleSyllable,
            collided_with: None,
            message: format!(
                "\"{normalized}\" is only {syllable_count} syllable and is prone to accidental triggers."
            ),
        });
    }

    if kind == TriggerKind::WakePhrase && (!(2..=4).contains(&word_count) || syllable_count < 3) {
        warnings.push(LintWarning {
            severity: LintSeverity::Warning,
            kind: LintWarningKind::WeakWakePhrase,
            collided_with: None,
            message: "Wake phrases should be 2 to 4 words and at least 3 syllables.".to_owned(),
        });
    }

    let phrase_phonetic = phonetic_key(&normalized);

    // Check collisions against `ofo-catalog` utterance templates and built-in shorthands.
    let mut seen_catalog = HashSet::new();
    for catalog_phrase in catalog_phrases() {
        if !seen_catalog.insert(catalog_phrase.clone()) {
            continue;
        }
        if catalog_phrase == normalized {
            warnings.push(LintWarning {
                severity: LintSeverity::Warning,
                kind: LintWarningKind::CatalogCollision,
                collided_with: Some(catalog_phrase.clone()),
                message: format!(
                    "\"{normalized}\" matches built-in command phrase \"{catalog_phrase}\"."
                ),
            });
            break;
        } else if is_phonetically_close(&normalized, &phrase_phonetic, &catalog_phrase) {
            warnings.push(LintWarning {
                severity: LintSeverity::Warning,
                kind: LintWarningKind::PhoneticCatalogCollision,
                collided_with: Some(catalog_phrase.clone()),
                message: format!(
                    "\"{normalized}\" sounds similar to built-in command phrase \"{catalog_phrase}\"."
                ),
            });
            break;
        }
    }

    // Check collisions against paired Peer names, aliases, groups, and local Node name.
    let mut seen_peers = HashSet::new();
    for raw_peer_name in directory.all_target_names() {
        let peer_norm = normalize_name(raw_peer_name);
        if peer_norm.is_empty() || !seen_peers.insert(peer_norm.clone()) {
            continue;
        }
        if peer_norm == normalized || peer_norm.replace('-', " ") == normalized.replace('-', " ") {
            warnings.push(LintWarning {
                severity: LintSeverity::Warning,
                kind: LintWarningKind::PeerCollision,
                collided_with: Some(raw_peer_name.to_owned()),
                message: format!("\"{normalized}\" collides with target name \"{raw_peer_name}\"."),
            });
            break;
        } else if is_phonetically_close(&normalized, &phrase_phonetic, &peer_norm) {
            warnings.push(LintWarning {
                severity: LintSeverity::Warning,
                kind: LintWarningKind::PhoneticPeerCollision,
                collided_with: Some(raw_peer_name.to_owned()),
                message: format!(
                    "\"{normalized}\" sounds similar to target name \"{raw_peer_name}\"."
                ),
            });
            break;
        }
    }

    // Check collisions against already-saved aliases/triggers.
    for &existing in existing_triggers {
        let existing_norm = normalize_phrase(existing);
        if existing_norm.is_empty() {
            continue;
        }
        if existing_norm == normalized
            || is_phonetically_close(&normalized, &phrase_phonetic, &existing_norm)
        {
            warnings.push(LintWarning {
                severity: LintSeverity::Warning,
                kind: LintWarningKind::ExistingTriggerCollision,
                collided_with: Some(existing.to_owned()),
                message: format!("\"{normalized}\" collides with existing trigger \"{existing}\"."),
            });
            break;
        }
    }

    TriggerLintReport {
        normalized_phrase: normalized,
        word_count,
        syllable_count,
        warnings,
    }
}

/// Counts approximate English syllables across all words in `phrase`.
pub fn count_syllables(phrase: &str) -> usize {
    phrase.split_whitespace().map(count_word_syllables).sum()
}

fn count_word_syllables(word: &str) -> usize {
    let letters: Vec<char> = word
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if letters.is_empty() {
        return usize::from(word.chars().any(|c| c.is_ascii_alphanumeric()));
    }

    let is_vowel = |c: char| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');

    let mut groups = 0usize;
    let mut prev_vowel = false;
    for &ch in &letters {
        let v = is_vowel(ch);
        if v && !prev_vowel {
            groups += 1;
        }
        prev_vowel = v;
    }

    let len = letters.len();
    if len >= 2 && letters[len - 1] == 'e' && groups > 1 {
        let ends_in_consonant_le =
            len >= 3 && letters[len - 2] == 'l' && !is_vowel(letters[len - 3]);
        if !ends_in_consonant_le {
            groups -= 1;
        }
    }

    groups.max(1)
}

/// Computes a lightweight phonetic key suitable for catching near-homophones across English words.
pub fn phonetic_key(phrase: &str) -> String {
    phrase
        .split_whitespace()
        .map(word_phonetic_key)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn word_phonetic_key(word: &str) -> String {
    let mut chars: Vec<char> = word
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if chars.is_empty() {
        return word.to_ascii_lowercase();
    }

    // Drop silent trailing 'e' on multi-character words ending in consonant + 'e'.
    if chars.len() > 2 && chars[chars.len() - 1] == 'e' && !is_vowel_char(chars[chars.len() - 2]) {
        chars.pop();
    }

    // Apply common English spelling-to-sound normalizations.
    let mut mapped = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let prev = if i > 0 {
            chars.get(i - 1).copied()
        } else {
            None
        };

        match (c, next) {
            ('p', Some('h')) => {
                mapped.push('f');
                i += 2;
                continue;
            }
            ('c', Some('k')) => {
                mapped.push('k');
                i += 2;
                continue;
            }
            ('q', Some('u')) => {
                mapped.push_str("kw");
                i += 2;
                continue;
            }
            ('k', Some('n')) if i == 0 => {
                mapped.push('n');
                i += 2;
                continue;
            }
            ('w', Some('r')) if i == 0 => {
                mapped.push('r');
                i += 2;
                continue;
            }
            ('g', Some('h')) => {
                i += 2;
                continue;
            }
            ('c', Some('e' | 'i' | 'y')) => mapped.push('s'),
            ('c', _) | ('q', _) => mapped.push('k'),
            ('z', _) => mapped.push('s'),
            ('x', _) => mapped.push_str("ks"),
            ('w', _) if prev.is_some_and(is_vowel_char) => {
                // Glide 'w' after vowel (e.g., "mewt" -> "mute")
            }
            _ => mapped.push(c),
        }
        i += 1;
    }

    // Collapse repeated characters and map vowel runs to 'a' (preserving leading vowel presence).
    let mut out = String::with_capacity(mapped.len());
    let mut last_char: Option<char> = None;
    for (idx, ch) in mapped.chars().enumerate() {
        let normalized = if is_vowel_char(ch) {
            if idx == 0 { ch } else { 'a' }
        } else {
            ch
        };
        if last_char != Some(normalized) {
            out.push(normalized);
            last_char = Some(normalized);
        }
    }
    out
}

fn is_vowel_char(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

fn is_phonetically_close(a_norm: &str, a_phonetic: &str, b_norm: &str) -> bool {
    let b_phonetic = phonetic_key(b_norm);
    if !a_phonetic.is_empty() && a_phonetic == b_phonetic {
        return true;
    }
    // Check edit distance <= 1 on words/phrases of reasonable length (>= 4 chars) to catch typos
    // and near-homophones without flagging unrelated 2-3 letter words.
    if a_norm.len() >= 4 && b_norm.len() >= 4 && levenshtein(a_norm, b_norm) <= 1 {
        return true;
    }
    if a_phonetic.len() >= 4 && b_phonetic.len() >= 4 && levenshtein(a_phonetic, &b_phonetic) <= 1 {
        return true;
    }
    false
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0usize; b_chars.len() + 1];

    for (i, &ac) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &bc) in b_chars.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        prev.copy_from_slice(&curr);
    }
    prev[b_chars.len()]
}

fn catalog_phrases() -> Vec<String> {
    let mut out = Vec::new();
    for def in &BUILTIN_CAPABILITIES {
        for &tpl in def.utterance_templates {
            let normalized_tpl = normalize_phrase(tpl);
            if !normalized_tpl.contains('{') {
                out.push(normalized_tpl);
            } else {
                // Also include the slot-stripped prefix stem (e.g., "find file", "open").
                let stem = strip_slots_to_stem(tpl);
                if !stem.is_empty() {
                    out.push(stem);
                }
            }
        }
    }
    for &shorthand in BUILTIN_SHORTHAND_PHRASES {
        out.push(shorthand.to_owned());
    }
    out
}

fn strip_slots_to_stem(tpl: &str) -> String {
    let mut words = Vec::new();
    for token in tpl.split_whitespace() {
        if token.starts_with('{') && token.ends_with('}') {
            break;
        }
        words.push(token.to_ascii_lowercase());
    }
    words.join(" ")
}

fn normalize_phrase(input: &str) -> String {
    input
        .trim()
        .trim_end_matches(['.', '!', '?', ',', ';'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
