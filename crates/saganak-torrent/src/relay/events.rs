//! Announce events librqbit doesn't send to HTTP trackers.

/// The query with any `event=` replaced.
pub fn with_event(query: &str, event: &str) -> String {
    let mut parts: Vec<&str> = query
        .split('&')
        .filter(|p| !p.is_empty() && !p.starts_with("event="))
        .collect();
    let event = format!("event={event}");
    parts.push(&event);
    parts.join("&")
}

pub fn has_event(query: &str) -> bool {
    query.split('&').any(|p| p.starts_with("event="))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_replace_others() {
        assert_eq!(with_event("a=1&event=started&b=2", "stopped"), "a=1&b=2&event=stopped");
        assert_eq!(with_event("", "completed"), "event=completed");
        assert!(has_event("a=1&event=started"));
        assert!(!has_event("a=1&nevent=x"));
    }
}
