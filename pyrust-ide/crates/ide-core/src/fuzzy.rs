/// Result of a fuzzy subsequence match against a candidate string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzyMatch {
    /// Higher scores indicate stronger matches.
    pub score: i32,
    /// Sorted Unicode character indices in `candidate` that matched `query`.
    pub match_indices: Vec<usize>,
}

const SCORE_START_OF_STRING: i32 = 24;
const SCORE_FILENAME_START: i32 = 24;
const SCORE_IN_FILENAME: i32 = 18;
const SCORE_PATH_BOUNDARY: i32 = 20;
const SCORE_WORD_BOUNDARY: i32 = 18;
const SCORE_CAMEL_BOUNDARY: i32 = 16;
const SCORE_EXACT_CASE: i32 = 2;
const SCORE_CONSECUTIVE: i32 = 24;
const SCORE_EXACT_PREFIX: i32 = 20;
const SCORE_EXACT_FILENAME_PREFIX: i32 = 28;
const SCORE_EXACT_NAME_MATCH: i32 = 50;
const GAP_OPEN_PENALTY: i32 = 4;
const GAP_EXTEND_PENALTY: i32 = 1;
const DP_CELL_LIMIT: usize = 16_384;
const NEG_INF: i32 = i32::MIN / 4;

/// Performs case-insensitive subsequence matching with path, filename, and word-boundary scoring.
///
/// Returned `match_indices` are Unicode scalar (`char`) indices into `candidate`.
/// An empty query returns a neutral match (`score = 0`, empty indices).
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    if query.is_empty() {
        return Some(FuzzyMatch {
            score: 0,
            match_indices: Vec::new(),
        });
    }

    let q_chars: Vec<char> = query.chars().collect();
    let q_lower: Vec<char> = q_chars.iter().map(|&c| fold_char(c)).collect();
    let c_chars: Vec<char> = candidate.chars().collect();
    let c_lower: Vec<char> = c_chars.iter().map(|&c| fold_char(c)).collect();

    if q_lower.len() > c_lower.len() {
        return None;
    }

    // Fast O(N) subsequence feasibility check before allocating DP tables.
    if !is_subsequence(&q_lower, &c_lower) {
        return None;
    }

    let filename_start = c_chars
        .iter()
        .rposition(|&ch| ch == '/' || ch == '\\')
        .map_or(0, |pos| pos + 1);

    let (mut score, match_indices) = if q_lower.len().saturating_mul(c_lower.len()) <= DP_CELL_LIMIT {
        dp_match(&q_chars, &q_lower, &c_chars, &c_lower, filename_start)?
    } else {
        greedy_match(&q_chars, &q_lower, &c_chars, &c_lower, filename_start)?
    };

    // Reward exact prefix / exact filename matches.
    if match_indices.first() == Some(&0) {
        score += SCORE_EXACT_PREFIX;
    }
    if match_indices.first() == Some(&filename_start) {
        let is_prefix = match_indices
            .iter()
            .enumerate()
            .all(|(i, &idx)| idx == filename_start + i);
        if is_prefix {
            score += SCORE_EXACT_FILENAME_PREFIX;
            if filename_start + q_lower.len() == c_lower.len() {
                score += SCORE_EXACT_NAME_MATCH;
            }
        }
    }

    // Mild length penalty so shorter, tighter matches rank ahead of longer paths.
    let len_penalty = (c_chars.len() as i32 / 2).min(60);
    score -= len_penalty;

    Some(FuzzyMatch {
        score,
        match_indices,
    })
}

fn fold_char(ch: char) -> char {
    if ch.is_ascii() {
        ch.to_ascii_lowercase()
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

fn is_subsequence(needle: &[char], haystack: &[char]) -> bool {
    let mut ni = 0;
    for &ch in haystack {
        if ch == needle[ni] {
            ni += 1;
            if ni == needle.len() {
                return true;
            }
        }
    }
    false
}

fn position_bonus(
    j: usize,
    q_orig: char,
    c_chars: &[char],
    filename_start: usize,
) -> i32 {
    let mut bonus = 0;
    let c_orig = c_chars[j];
    if q_orig == c_orig {
        bonus += SCORE_EXACT_CASE;
    }
    if j == 0 {
        bonus += SCORE_START_OF_STRING;
    }
    if j == filename_start && filename_start > 0 {
        bonus += SCORE_FILENAME_START;
    } else if j > 0 {
        let prev = c_chars[j - 1];
        if prev == '/' || prev == '\\' {
            bonus += SCORE_PATH_BOUNDARY;
        } else if matches!(prev, '_' | '-' | '.' | ' ') {
            bonus += SCORE_WORD_BOUNDARY;
        } else if (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && c_orig.is_ascii_uppercase()
        {
            bonus += SCORE_CAMEL_BOUNDARY;
        }
    }
    if j >= filename_start {
        bonus += SCORE_IN_FILENAME;
    }
    bonus
}

fn dp_match(
    q_chars: &[char],
    q_lower: &[char],
    c_chars: &[char],
    c_lower: &[char],
    filename_start: usize,
) -> Option<(i32, Vec<usize>)> {
    let q_len = q_lower.len();
    let c_len = c_lower.len();

    // `m[i * c_len + j]` = best score when `q[i]` matches `c[j]`.
    // `bt[i * c_len + j]` = predecessor column `k` in row `i - 1` (usize::MAX for row 0).
    let mut m = vec![NEG_INF; q_len * c_len];
    let mut bt = vec![usize::MAX; q_len * c_len];

    for j in 0..c_len {
        if q_lower[0] == c_lower[j] {
            m[j] = position_bonus(j, q_chars[0], c_chars, filename_start);
        }
    }

    for i in 1..q_len {
        let prev_row = (i - 1) * c_len;
        let cur_row = i * c_len;

        // Tracks best non-consecutive predecessor score decayed by gap distance.
        let mut best_gap_score = NEG_INF;
        let mut best_gap_idx = usize::MAX;

        for j in 1..c_len {
            if best_gap_score > NEG_INF {
                best_gap_score -= GAP_EXTEND_PENALTY;
            }
            if j >= 2 {
                let cand_prev = m[prev_row + j - 2];
                if cand_prev > NEG_INF {
                    let opened = cand_prev - GAP_OPEN_PENALTY - GAP_EXTEND_PENALTY;
                    if opened > best_gap_score {
                        best_gap_score = opened;
                        best_gap_idx = j - 2;
                    }
                }
            }

            if q_lower[i] != c_lower[j] {
                continue;
            }

            let pos = position_bonus(j, q_chars[i], c_chars, filename_start);
            let consec_prev = m[prev_row + j - 1];
            let consec_score = if consec_prev > NEG_INF {
                consec_prev + SCORE_CONSECUTIVE + pos
            } else {
                NEG_INF
            };
            let gap_score = if best_gap_score > NEG_INF {
                best_gap_score + pos
            } else {
                NEG_INF
            };

            if consec_score >= gap_score && consec_score > NEG_INF {
                m[cur_row + j] = consec_score;
                bt[cur_row + j] = j - 1;
            } else if gap_score > NEG_INF {
                m[cur_row + j] = gap_score;
                bt[cur_row + j] = best_gap_idx;
            }
        }
    }

    let last_row = (q_len - 1) * c_len;
    let mut best_score = NEG_INF;
    let mut best_end = None;
    for j in 0..c_len {
        let s = m[last_row + j];
        if s > best_score {
            best_score = s;
            best_end = Some(j);
        }
    }

    let mut col = best_end?;
    let mut indices = Vec::with_capacity(q_len);
    for i in (0..q_len).rev() {
        indices.push(col);
        col = bt[i * c_len + col];
    }
    indices.reverse();
    Some((best_score, indices))
}

fn greedy_match(
    q_chars: &[char],
    q_lower: &[char],
    c_chars: &[char],
    c_lower: &[char],
    filename_start: usize,
) -> Option<(i32, Vec<usize>)> {
    let start_offset = if filename_start > 0 && is_subsequence(q_lower, &c_lower[filename_start..])
    {
        filename_start
    } else {
        0
    };

    let mut indices = Vec::with_capacity(q_lower.len());
    let mut qi = 0;
    let mut score = 0;
    let mut prev_match: Option<usize> = None;

    for j in start_offset..c_lower.len() {
        if c_lower[j] == q_lower[qi] {
            score += position_bonus(j, q_chars[qi], c_chars, filename_start);
            if let Some(prev) = prev_match {
                if j == prev + 1 {
                    score += SCORE_CONSECUTIVE;
                } else {
                    let gap = (j - prev - 1) as i32;
                    score -= GAP_OPEN_PENALTY + gap * GAP_EXTEND_PENALTY;
                }
            }
            prev_match = Some(j);
            indices.push(j);
            qi += 1;
            if qi == q_lower.len() {
                return Some((score, indices));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match;

    #[test]
    fn empty_query_returns_neutral_match() {
        let res = fuzzy_match("", "pkg/main.py").unwrap();
        assert_eq!(res.score, 0);
        assert!(res.match_indices.is_empty());
    }

    #[test]
    fn non_matching_query_returns_none() {
        assert!(fuzzy_match("xyz", "helpers.py").is_none());
        assert!(fuzzy_match("longer_query", "short.py").is_none());
        assert!(fuzzy_match("ba", "ab").is_none());
    }

    #[test]
    fn prefers_filename_and_tight_matches_over_directory_matches() {
        let file_match = fuzzy_match("app", "src/app/app.py").unwrap();
        assert_eq!(file_match.match_indices, vec![8, 9, 10]);

        let short_exact = fuzzy_match("main", "main.py").unwrap();
        let deep_file = fuzzy_match("main", "pkg/sub/main.py").unwrap();
        let dir_only = fuzzy_match("main", "pkg/main/utils.py").unwrap();
        assert!(short_exact.score > deep_file.score);
        assert!(deep_file.score > dir_only.score);
    }

    #[test]
    fn scores_word_and_camel_case_boundaries_and_returns_exact_char_indices() {
        let snake = fuzzy_match("gd", "goto_definition.rs").unwrap();
        assert_eq!(snake.match_indices, vec![0, 5]);

        let camel = fuzzy_match("WI", "WorkspaceIndex").unwrap();
        assert_eq!(camel.match_indices, vec![0, 9]);

        let scattered = fuzzy_match("foo", "f_o_o_bar").unwrap();
        let streak = fuzzy_match("foo", "foo_bar").unwrap();
        assert!(streak.score > scattered.score);

        let unicode = fuzzy_match("λg", "α_λgreet").unwrap();
        assert_eq!(unicode.match_indices, vec![2, 3]);
    }
}
