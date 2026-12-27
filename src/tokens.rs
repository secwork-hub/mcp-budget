//! Deterministic zero-dependency token estimator calibrated for English,
//! Cyrillic, CJK, JSON, and source code.

/// Estimates the token count of `text` without external tokenizers.
///
/// Calibration rules:
/// - CJK ideographs / kana / hangul: ~1.5 tokens per character (accumulated and rounded up).
/// - Cyrillic words: ~chars / 3 (minimum 1 token per word).
/// - ASCII / Latin / numeric words: ~chars / 4 (minimum 1 token per word).
/// - Structural JSON and code punctuation (`{`, `}`, `[`, `]`, `:`, `,`, `"`, `;`, etc.):
///   counted directly so dense JSON schemas are not under-estimated.
/// - Whitespace is treated as a separator and not counted on its own.
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }

    let mut total_half_tokens: usize = 0; // stored in units of 0.5 tokens for exact CJK math
    let mut word_ascii_chars: usize = 0;
    let mut word_cyrillic_chars: usize = 0;
    let mut word_other_chars: usize = 0;

    let flush_word = |ascii: &mut usize,
                      cyrillic: &mut usize,
                      other: &mut usize,
                      half_tokens: &mut usize| {
        if *ascii > 0 {
            let t = (*ascii).div_ceil(4);
            *half_tokens += t * 2;
            *ascii = 0;
        }
        if *cyrillic > 0 {
            let t = (*cyrillic).div_ceil(3);
            *half_tokens += t * 2;
            *cyrillic = 0;
        }
        if *other > 0 {
            let t = (*other).div_ceil(3);
            *half_tokens += t * 2;
            *other = 0;
        }
    };

    for ch in text.chars() {
        if ch.is_whitespace() {
            flush_word(
                &mut word_ascii_chars,
                &mut word_cyrillic_chars,
                &mut word_other_chars,
                &mut total_half_tokens,
            );
            continue;
        }

        if is_cjk(ch) {
            flush_word(
                &mut word_ascii_chars,
                &mut word_cyrillic_chars,
                &mut word_other_chars,
                &mut total_half_tokens,
            );
            // ~1.5 tokens per CJK character
            total_half_tokens += 3;
            continue;
        }

        if is_cyrillic(ch) {
            word_cyrillic_chars += 1;
            continue;
        }

        if ch.is_ascii_alphanumeric() || ch == '_' {
            word_ascii_chars += 1;
            continue;
        }

        if ch.is_ascii_punctuation() {
            flush_word(
                &mut word_ascii_chars,
                &mut word_cyrillic_chars,
                &mut word_other_chars,
                &mut total_half_tokens,
            );
            // Structural JSON / code punctuation typically maps to ~0.5-1 token;
            // count structural delimiters as 1 token and minor punctuation as 0.5 token.
            if matches!(
                ch,
                '{' | '}' | '[' | ']' | ':' | ',' | '"' | '\'' | ';' | '=' | '<' | '>' | '/' | '\\'
            ) {
                total_half_tokens += 2;
            } else {
                total_half_tokens += 1;
            }
            continue;
        }

        // Remaining Unicode alphanumeric or symbol characters
        if ch.is_alphanumeric() {
            word_other_chars += 1;
        } else {
            flush_word(
                &mut word_ascii_chars,
                &mut word_cyrillic_chars,
                &mut word_other_chars,
                &mut total_half_tokens,
            );
            total_half_tokens += 2;
        }
    }

    flush_word(
        &mut word_ascii_chars,
        &mut word_cyrillic_chars,
        &mut word_other_chars,
        &mut total_half_tokens,
    );

    total_half_tokens.div_ceil(2)
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x309F   // Hiragana
            | 0x30A0..=0x30FF // Katakana
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0x20000..=0x2A6DF // CJK Unified Ideographs Extension B
    )
}

fn is_cyrillic(ch: char) -> bool {
    matches!(ch as u32, 0x0400..=0x052F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F)
}
