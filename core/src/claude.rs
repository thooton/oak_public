//! Claude logins: Claude Code's OAuth client, its renewal request, and what
//! an account's profile says.

use serde_json::{Value, json};

pub const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
/// The anthropic-beta header an OAuth token goes with.
pub const OAUTH_BETA: &str = "oauth-2025-04-20";
/// What a renewal asks for (a sign-in asks for `org:create_api_key` too).
pub const SCOPES: &str = "user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";

/// The login server's request for new tokens.
pub fn renewal(refresh: &str) -> Value {
    json!({"grant_type": "refresh_token", "client_id": CLIENT_ID, "refresh_token": refresh, "scope": SCOPES})
}

/// Who an account is, from its OAuth profile.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub email: String,
    pub plan: String,
}

pub fn read_profile(p: &Value) -> Profile {
    let (a, org) = (&p["account"], &p["organization"]);
    let first = |keys: [&str; 2]| keys.iter().find_map(|k| a[*k].as_str().filter(|s| !s.is_empty())).unwrap_or("").to_string();
    // Max comes in two sizes, told apart by the rate-limit tier
    // ("default_claude_max_20x"), as Claude Code reads it.
    let tier = org["rate_limit_tier"].as_str().unwrap_or("");
    let kind = org["organization_type"].as_str().unwrap_or("");
    let plan = match (a["has_claude_max"] == true, a["has_claude_pro"] == true) {
        _ if kind == "claude_team" => team_seat(org["seat_tier"].as_str().unwrap_or(""), tier),
        (true, _) if tier.ends_with("20x") => "Max 20x",
        (true, _) if tier.ends_with("5x") => "Max 5x",
        (true, _) => "Max",
        (_, true) => "Pro",
        _ => kind,
    };
    Profile {
        id: a["uuid"].as_str().unwrap_or("").to_string(),
        name: first(["display_name", "full_name"]),
        email: first(["email", "email_address"]),
        plan: plan.to_string(),
    }
}

/// A Claude plan as users see it. Accounts keep the plan as it was first
/// named ("Max 5x", "Max 20x": stored accounts and usage logs carry those),
/// and Anthropic now calls those two Max and Ultra.
pub fn plan_label(plan: &str) -> &str {
    match plan {
        "Max 5x" => "Max",
        "Max 20x" => "Ultra",
        p => p,
    }
}

/// A Team seat's kind, from the profile's `seat_tier` ("team_tier_1" on a
/// Premium seat) or, without one, its rate-limit tier (a Premium seat's is
/// "default_claude_max_5x", a Standard one's "default_raven").
pub fn team_seat(seat: &str, tier: &str) -> &'static str {
    let seat = seat.to_ascii_lowercase();
    match () {
        _ if seat.contains("premium") || seat == "team_tier_1" => "Team Premium",
        _ if seat.contains("standard") => "Team Standard",
        _ if seat.is_empty() && tier.contains("claude_max") => "Team Premium",
        _ => "Team Standard",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles() {
        let p = |a: Value, o: Value| read_profile(&json!({"account": a, "organization": o})).plan;
        assert_eq!(p(json!({"has_claude_max": true}), json!({"rate_limit_tier": "default_claude_max_20x"})), "Max 20x");
        assert_eq!(p(json!({"has_claude_pro": true}), json!({})), "Pro");
        assert_eq!(p(json!({}), json!({"organization_type": "claude_team", "seat_tier": "team_tier_1"})), "Team Premium");
        assert_eq!(p(json!({}), json!({"organization_type": "claude_enterprise"})), "claude_enterprise");
        let who = read_profile(&json!({"account": {"uuid": "u", "email_address": "a@b.c", "display_name": "", "full_name": "A B"}}));
        assert_eq!(who, Profile { id: "u".into(), name: "A B".into(), email: "a@b.c".into(), plan: String::new() });
    }
}
