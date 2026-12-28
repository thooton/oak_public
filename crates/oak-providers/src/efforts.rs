//! Effort level tables and per-model effort resolution across all providers.

/// Every effort level a model may have, lowest first.
pub const EFFORTS: [&str; 7] = ["minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

/// The levels most models have: all of them but minimal and ultra.
pub const STANDARD_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The effort levels `model` tells apart, lowest first.
pub fn efforts(model: &str) -> Vec<&'static str> {
    if let Some(m) = crate::openrouter::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::codex::model(model) {
        return m.efforts.to_vec();
    }
    if crate::antigravity::serves(model) {
        return crate::antigravity::efforts(model);
    }
    if let Some(m) = crate::freebuff::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::nodeclub::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::refuseless::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::musecode::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::quick::model(model) {
        return m.efforts.to_vec();
    }
    if crate::local::serves(model) {
        return crate::local::EFFORTS.to_vec();
    }
    if crate::provided::serves(model) {
        return crate::provided::model(model)
            .map(|m| m.efforts)
            .unwrap_or_default();
    }
    match crate::api::claude_efforts(model) {
        Some(levels) => EFFORTS
            .iter()
            .copied()
            .filter(|e| levels.iter().any(|l| l == e))
            .collect(),
        None => STANDARD_EFFORTS.to_vec(),
    }
}

/// `effort` as `model` takes it.
pub fn effort_for(model: &str, effort: &str) -> String {
    let levels = efforts(model);
    if levels.contains(&effort) {
        return effort.to_string();
    }
    let rank = |e: &str| EFFORTS.iter().position(|x| *x == e);
    let want = rank(effort).unwrap_or_else(|| rank("medium").unwrap_or(0));
    let up = levels.iter().find(|l| rank(l).is_some_and(|r| r >= want));
    up.or(levels.last())
        .map_or(String::new(), |l| l.to_string())
}
