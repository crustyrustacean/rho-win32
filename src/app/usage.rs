//! The footer's arithmetic: tokens, cache hit rate, expenditure.
//!
//! Ported from rho-egui's `app/footer.rs` and `util/formatting.rs`.
//! rho-egui had no unit tests for these - its `usage_tests` are state
//! tests - so the tests here are written from the documented rules.
#![forbid(unsafe_code)]

use serde_json::Value;

/// Milliseconds as seconds with one decimal: the reasoning block's time.
pub fn format_secs(ms: u64) -> String {
    format!("{:.1}s", ms as f64 / 1000.0)
}

/// A token count for the footer: plain below a thousand, `k` above.
pub fn tokens(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{:.1}k", n as f64 / 1000.0)
    }
}

/// The share of input tokens served from cache. `n/a` when no input
/// tokens have been recorded, so a provider with no prompt caching reads
/// as *absent* rather than as a broken 0%. Some providers over-report
/// cached tokens, so the value is clamped at 100%.
pub fn cache_hit_rate(input: u64, cached: u64) -> String {
    if input == 0 {
        return "n/a".to_string();
    }
    let pct = (cached as f64 / input as f64 * 100.0).min(100.0);
    format!("{pct:.0}%")
}

/// A modification time as a relative phrase - "just now", "3h ago" -
/// by distance from `now`. Pure: the caller supplies the clock, so
/// this is testable at every boundary. A timestamp in the future
/// (clock skew) is "just now".
pub fn relative_time(secs: u64, now: u64) -> String {
    let delta = now.saturating_sub(secs);
    if delta < 60 {
        "just now".to_owned()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else if delta < 86_400 * 7 {
        format!("{}d ago", delta / 86_400)
    } else if delta < 86_400 * 30 {
        format!("{}w ago", delta / (86_400 * 7))
    } else {
        format!("{}mo ago", delta / (86_400 * 30))
    }
}

/// A session file's size. rho reports whole KiB (`sizeKb`): as `K`
/// below a mebibyte, as `M` above.
pub fn format_size_kb(size_kb: u64) -> String {
    if size_kb >= 1024 {
        format!("{:.1}M", size_kb as f64 / 1024.0)
    } else {
        format!("{size_kb}K")
    }
}

/// A single label/value pair in a stats table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatRow {
    pub label: String,
    pub value: String,
}

/// A titled group of label/value rows, rendered as a two-column table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatSection {
    pub title: String,
    pub rows: Vec<StatRow>,
}

fn row(label: &str, value: impl Into<String>) -> StatRow {
    StatRow {
        label: label.into(),
        value: value.into(),
    }
}

fn ju64(v: Option<&Value>, key: &str) -> u64 {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// The recorded cost, as rows at the end of the API usage section -
/// naming its limits: "known expenditure" when partial, "cost" when
/// not; and a row for each limit.
impl Expenditure {
    fn append_to(self, mut rows: Vec<StatRow>) -> Vec<StatRow> {
        rows.push(row(
            if self.partial() {
                "known expenditure"
            } else {
                "cost"
            },
            format!("${:.4}", self.total),
        ));
        if self.unpriced_requests() > 0 {
            rows.push(row(
                "unpriced requests",
                self.unpriced_requests().to_string(),
            ));
        }
        if self.history_incomplete() {
            rows.push(row("usage history", "Incomplete"));
        }
        rows
    }
}

/// A `getSessionStats` result as titled two-column sections for the
/// Stats and Context modals. rho-egui's seven, in its order. A number
/// rho did not send is a zero - an absent section still renders.
pub fn stats_sections(result: &Value, expenditure: Expenditure) -> Vec<StatSection> {
    let api = result.get("apiUsage");
    let role = result.get("roleTokens");
    let resolution = result.get("resolutionTokens");
    let phase = result.get("phaseTokens");
    let k = tokens;
    let used = ju64(Some(result), "estimatedUsed");
    let util = ju64(Some(result), "utilizationPercent");
    vec![
        StatSection {
            title: "Context".into(),
            rows: vec![
                row("window", k(ju64(Some(result), "contextWindow"))),
                row("used", format!("{} ({}%)", k(used), util)),
                row("remaining", k(ju64(Some(result), "estimatedRemaining"))),
                row(
                    "completion reserve",
                    k(ju64(Some(result), "completionReserve")),
                ),
            ],
        },
        StatSection {
            title: "Session".into(),
            rows: vec![
                row("messages", ju64(Some(result), "messageCount").to_string()),
                row(
                    "entries",
                    format!(
                        "{} ({} on path, {} compacted)",
                        ju64(Some(result), "entryCount"),
                        ju64(Some(result), "pathEntryCount"),
                        ju64(Some(result), "compactedEntryCount")
                    ),
                ),
            ],
        },
        StatSection {
            title: "Role tokens".into(),
            rows: vec![
                row("system", k(ju64(role, "system"))),
                row("user", k(ju64(role, "user"))),
                row("assistant", k(ju64(role, "assistant"))),
                row("tool", k(ju64(role, "tool"))),
            ],
        },
        StatSection {
            title: "Resolution".into(),
            rows: vec![
                row("full", k(ju64(resolution, "full"))),
                row("outlined", k(ju64(resolution, "outlined"))),
                row("summarized", k(ju64(resolution, "summarized"))),
                row("pinned", k(ju64(resolution, "pinned"))),
            ],
        },
        StatSection {
            title: "API usage".into(),
            rows: expenditure.append_to(vec![
                row("input", k(ju64(api, "totalInputTokens"))),
                row("output", k(ju64(api, "totalOutputTokens"))),
                row("cached", k(ju64(api, "totalCachedTokens"))),
                row(
                    "cache hit rate",
                    cache_hit_rate(
                        ju64(api, "totalInputTokens"),
                        ju64(api, "totalCachedTokens"),
                    ),
                ),
                row("total", k(ju64(api, "totalTokens"))),
                row("requests", ju64(api, "requestCount").to_string()),
            ]),
        },
        StatSection {
            title: "Compaction".into(),
            rows: vec![
                row(
                    "compaction tokens",
                    k(ju64(Some(result), "compactionTokens")),
                ),
                row(
                    "compacted entries",
                    ju64(Some(result), "compactedEntryCount").to_string(),
                ),
            ],
        },
        StatSection {
            title: "Phase tokens".into(),
            rows: vec![
                row("exploration", k(ju64(phase, "exploration"))),
                row("execution", k(ju64(phase, "execution"))),
                row("verification", k(ju64(phase, "verification"))),
                row("conclusion", k(ju64(phase, "conclusion"))),
                row("unclassified", k(ju64(phase, "unclassified"))),
            ],
        },
    ]
}

/// Recorded cost and the limits of the most recent session statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Expenditure {
    pub total: f64,
    history_incomplete: bool,
    unpriced_requests: u64,
}

impl Expenditure {
    /// Read the `api` object of a `getSessionStats` result. A missing
    /// payload reads as zero and complete - the state machine decides
    /// whether that is *confirmed* (rho-egui's `missing_cost_is_not_a_
    /// confirmed_zero`).
    pub fn from_api_usage(api: Option<&Value>) -> Self {
        Self {
            total: api
                .and_then(|a| a.get("totalCost"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            history_incomplete: api
                .and_then(|a| a.get("historyIncomplete"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            unpriced_requests: api
                .and_then(|a| a.get("unpricedRequests"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
        }
    }

    /// Whether the figure is known to be less than the whole story.
    pub fn partial(self) -> bool {
        self.history_incomplete || self.unpriced_requests > 0
    }

    pub fn history_incomplete(self) -> bool {
        self.history_incomplete
    }

    pub fn unpriced_requests(self) -> u64 {
        self.unpriced_requests
    }

    /// The footer's words: four decimals, and ` (partial)` when partial.
    pub fn footer(self) -> String {
        let suffix = if self.partial() { " (partial)" } else { "" };
        format!("${:.4}{suffix}", self.total)
    }
}

#[cfg(test)]
// Tests assert by name: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tokens_below_a_thousand_are_plain() {
        assert_eq!(tokens(0), "0");
        assert_eq!(tokens(999), "999");
    }

    #[test]
    fn tokens_from_a_thousand_are_k_with_one_decimal() {
        assert_eq!(tokens(1000), "1.0k");
        assert_eq!(tokens(1500), "1.5k");
        assert_eq!(tokens(2_500_000), "2500.0k");
    }

    #[test]
    fn cache_hit_rate_is_na_with_no_input() {
        // A provider with no prompt caching reads as absent, not as a broken 0%.
        assert_eq!(cache_hit_rate(0, 0), "n/a");
        assert_eq!(cache_hit_rate(0, 50), "n/a");
    }

    #[test]
    fn cache_hit_rate_rounds_to_whole_percent() {
        assert_eq!(cache_hit_rate(1000, 250), "25%");
        assert_eq!(cache_hit_rate(3, 1), "33%");
        assert_eq!(cache_hit_rate(1000, 0), "0%");
    }

    #[test]
    fn cache_hit_rate_clamps_at_100_percent() {
        // Some providers over-report cached tokens.
        assert_eq!(cache_hit_rate(100, 150), "100%");
        assert_eq!(cache_hit_rate(100, 100), "100%");
    }

    #[test]
    fn expenditure_footer_has_four_decimals() {
        let e = Expenditure::from_api_usage(Some(&json!({"totalCost": 0.0042})));
        assert_eq!(e.footer(), "$0.0042");
    }

    #[test]
    fn expenditure_footer_says_partial_when_history_is_incomplete() {
        let e = Expenditure::from_api_usage(Some(
            &json!({"totalCost": 1.5, "historyIncomplete": true}),
        ));
        assert!(e.partial());
        assert_eq!(e.footer(), "$1.5000 (partial)");
    }

    #[test]
    fn expenditure_footer_says_partial_when_requests_are_unpriced() {
        let e =
            Expenditure::from_api_usage(Some(&json!({"totalCost": 1.5, "unpricedRequests": 2})));
        assert!(e.partial());
        assert_eq!(e.footer(), "$1.5000 (partial)");
    }

    #[test]
    fn expenditure_is_complete_by_default_and_from_a_missing_payload() {
        assert!(!Expenditure::default().partial());
        assert_eq!(Expenditure::default().footer(), "$0.0000");
        assert!(!Expenditure::from_api_usage(None).partial());
        assert_eq!(Expenditure::from_api_usage(None).footer(), "$0.0000");
    }

    #[test]
    fn expenditure_reads_its_fields() {
        let e = Expenditure::from_api_usage(Some(
            &json!({"totalCost": 2.25, "historyIncomplete": true, "unpricedRequests": 7}),
        ));
        assert_eq!(e.total, 2.25);
        assert_eq!(e.unpriced_requests(), 7);
        assert!(e.history_incomplete());
    }
}
