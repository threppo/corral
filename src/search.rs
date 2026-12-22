//! Pure text matching and ranking shared by in-Corral/Gate search and global Find Anything.
//!
//! Matching ignores case. A word typed without accents also finds names that have them ("zolta" finds
//! "Żółta"); a word typed with an accent only finds names with that accent. `type_ahead.rs` does the same.
//! Multi-word queries require every whitespace-separated token to match either the display name or the file name.

/// Lowercase without accents, for the Latin letters of European languages. Other characters stay as they are.
pub fn plain(text: &str) -> String {
    if text.is_ascii() { return text.to_ascii_lowercase(); }
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        out.push(match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ĥ' | 'ħ' => 'h',
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ĵ' => 'j',
            'ķ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
            'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ŵ' => 'w',
            'ý' | 'ÿ' | 'ŷ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            // a separate accent mark, as file names from a Mac have them
            '\u{300}'..='\u{36f}' => continue,
            other => other,
        });
    }
    out
}

/// A name to search in: as written and without accents, both in lowercase.
struct Name { exact: String, plain: Option<String> }

impl Name {
    fn new(text: &str) -> Self {
        Self { exact: text.to_lowercase(), plain: (!text.is_ascii()).then(|| plain(text)) }
    }
    /// The form to compare with `query`, which is in lowercase: a query with an accent asks for that accent.
    fn for_query(&self, query: &str) -> &str {
        self.plain.as_deref().filter(|_| query.is_ascii()).unwrap_or(&self.exact)
    }
}

/// A searchable entry across Corrals, Folder Gates, and loose desktop items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub display_name: String,
    pub parsing_name: String,
    /// Human-readable origin label shown on the right of each row (e.g. "Downloads · Gate", "Work", "Desktop").
    pub location: String,
    /// Corral or Gate id, or `None` for loose desktop items.
    pub group_id: Option<u64>,
    /// Gate id when the item comes from a Folder Gate's listing.
    pub gate_id: Option<u64>,
    /// Zero-based Range index where this item lives (0 when Ranges are off or pinned to all Ranges).
    pub range: i32,
    pub is_folder: bool,
}

/// One ranked match referencing an index in the caller's `candidates` slice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub index: usize,
    pub score: u32,
}

/// True when `query` (trimmed; empty matches everything) matches `display_name` or the file name
/// component of `parsing_name`.
pub fn matches_item(query: &str, display_name: &str, parsing_name: &str) -> bool {
    score_item(query, display_name, parsing_name, None).is_some()
}

/// Score a single item against `query`. Higher is better; `None` means no match.
///
/// An empty or whitespace-only query returns `Some(0)` so callers can list unfiltered items in
/// their natural order. Multi-word queries require every token to match.
pub fn score_item(
    query: &str,
    display_name: &str,
    parsing_name: &str,
    location: Option<&str>,
) -> Option<u32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let display = Name::new(display_name);
    let file_name = Name::new(parsing_name.rsplit(['\\', '/']).next().unwrap_or(parsing_name));
    let loc = location.map(Name::new);

    let tokens: Vec<String> = trimmed.split_whitespace().map(str::to_lowercase).collect();
    if tokens.is_empty() {
        return Some(0);
    }

    let mut total: u32 = 0;
    for token in &tokens {
        let best = score_token(display.for_query(token), token)
            .map(|s| s + 40)
            .into_iter()
            .chain(score_token(file_name.for_query(token), token).map(|s| s + 20))
            .chain(loc.as_ref().and_then(|l| score_token(l.for_query(token), token)))
            .max()?;
        total = total.saturating_add(best);
    }

    // Whole-query bonuses reward exact and prefix display-name matches above multi-token scatters.
    let full = trimmed.to_lowercase();
    let display = display.for_query(&full);
    if display == full {
        total = total.saturating_add(400);
    } else if display.starts_with(&full) {
        total = total.saturating_add(200);
    } else if display.contains(&full) {
        total = total.saturating_add(80);
    }

    // Prefer shorter display names on ties (e.g. "Note" over "Notebook Backup 2026").
    let brevity = 64u32.saturating_sub(display.chars().count().min(64) as u32);
    Some(total.saturating_add(brevity))
}

fn score_token(haystack: &str, token: &str) -> Option<u32> {
    let at = haystack.find(token)?;
    if haystack == token {
        return Some(300);
    }
    if at == 0 {
        return Some(220);
    }
    let prev = haystack[..at].chars().next_back();
    let boundary = prev.is_some_and(|c| matches!(c, ' ' | '-' | '_' | '.' | '(' | '[' | '/'));
    Some(if boundary { 160 } else { 100 })
}

/// Rank `candidates` against `query`, returning at most `limit` matches ordered best-first
/// (ties broken by display name, then original index).
pub fn rank(query: &str, candidates: &[Candidate], limit: usize) -> Vec<Match> {
    if limit == 0 {
        return Vec::new();
    }
    let mut matches: Vec<Match> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, c)| {
            let score = score_item(query, &c.display_name, &c.parsing_name, Some(&c.location))?;
            Some(Match { index, score })
        })
        .collect();
    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| {
                candidates[a.index]
                    .display_name
                    .to_lowercase()
                    .cmp(&candidates[b.index].display_name.to_lowercase())
            })
            .then_with(|| a.index.cmp(&b.index))
    });
    matches.truncate(limit);
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(display: &str, path: &str, location: &str) -> Candidate {
        Candidate {
            display_name: display.into(),
            parsing_name: path.into(),
            location: location.into(),
            group_id: Some(1),
            gate_id: None,
            range: 0,
            is_folder: false,
        }
    }

    #[test]
    fn exact_prefix_word_boundary_and_substring_rank_in_order() {
        let items = vec![
            candidate("myreport", r"C:\d\myreport.txt", "Files"),
            candidate("annual-report", r"C:\d\annual-report.pdf", "Files"),
            candidate("Report 2026", r"C:\d\Report 2026.pdf", "Files"),
            candidate("Report", r"C:\d\Report.pdf", "Files"),
        ];
        let ranked = rank("report", &items, 10);
        let names: Vec<&str> = ranked.iter().map(|m| items[m.index].display_name.as_str()).collect();
        assert_eq!(names, vec!["Report", "Report 2026", "annual-report", "myreport"]);
    }

    #[test]
    fn multi_word_query_matches_tokens_across_name_and_extension_or_location() {
        let items = vec![
            candidate("Invoice Autumn", r"C:\Downloads\Invoice Autumn.pdf", "Downloads"),
            candidate("Invoice Autumn", r"C:\Desktop\Invoice Autumn.docx", "Work"),
            candidate("Vacation", r"C:\Downloads\Vacation.jpg", "Downloads"),
        ];
        let ranked = rank("invoice pdf", &items, 10);
        assert_eq!(ranked.len(), 1);
        assert_eq!(items[ranked[0].index].parsing_name, r"C:\Downloads\Invoice Autumn.pdf");

        let by_loc = rank("invoice work", &items, 10);
        assert_eq!(by_loc.len(), 1);
        assert_eq!(items[by_loc[0].index].location, "Work");
    }

    #[test]
    fn words_without_accents_find_accented_names_but_not_the_other_way() {
        assert!(matches_item("łódź", "Łódź Plan", r"C:\Desktop\Łódź Plan.txt"));
        assert!(matches_item("lodz", "Łódź Plan", r"C:\Desktop\Łódź Plan.txt"));
        assert!(matches_item("ZOLTA not", "Żółta notatka", r"C:\Desktop\Żółta notatka.md"));
        assert!(!matches_item("łódź", "Lodz Plan", r"C:\Desktop\Lodz Plan.txt"));
        assert_eq!(plain("ZAŻÓŁĆ GĘŚLĄ JAŹŃ"), "zazolc gesla jazn");
        assert_eq!(plain("Cafe\u{301} 東京"), "cafe 東京");
        assert!(matches_item("", "Anything", r"C:\Desktop\Anything.txt"));
    }

    #[test]
    fn limit_caps_returned_results() {
        let items: Vec<_> = (0..20)
            .map(|i| candidate(&format!("File {i}"), &format!(r"C:\d\File {i}.txt"), "Files"))
            .collect();
        assert_eq!(rank("file", &items, 5).len(), 5);
        assert_eq!(rank("file", &items, 0).len(), 0);
    }
}
