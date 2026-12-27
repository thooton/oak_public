//! How providers look: their logos, and the provider boxes on Home (each
//! provider's accounts summed: their limits, credits, or "free").

use super::*;
use crate::composer::{framed_box, kv, meter};
use crate::providers::{Kind, Metered};
use crate::widgets::chevron_v;

/// Provider `p`'s logo (from assets/), as a texture.
pub(crate) fn logo(ctx: &egui::Context, p: Kind) -> egui::TextureHandle {
    let id = Id::unique(("provider-logo", p.id()));
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    let bytes: &[u8] = match p {
        Kind::Claude => include_bytes!("../assets/logo-claude.png"),
        Kind::Codex => include_bytes!("../assets/logo-codex.png"),
        Kind::Antigravity => include_bytes!("../assets/logo-antigravity.png"),
        Kind::OpenRouter => include_bytes!("../assets/logo-openrouter.png"),
        Kind::NodeClub => include_bytes!("../assets/logo-nodeclub.png"),
        Kind::Freebuff => include_bytes!("../assets/logo-freebuff.png"),
        Kind::Refuseless => include_bytes!("../assets/logo-refuseless.png"),
        Kind::MuseCode => include_bytes!("../assets/logo-musecode.png"),
        Kind::Quick => include_bytes!("../assets/logo-quick.png"),
        Kind::Local => include_bytes!("../assets/logo-local.png"),
        Kind::Plugin => &[],
    };
    // A plugin's provider gives its own (Oak's when it has none, or one
    // that doesn't decode).
    let own = (p == Kind::Plugin).then(crate::provided::logo).flatten().and_then(|b| image::load_from_memory(&b).ok());
    let img = own.unwrap_or_else(|| image::load_from_memory(if bytes.is_empty() { crate::window::ICON_PNG } else { bytes }).expect("built-in logo decodes")).to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let tex = ctx.load_texture(format!("logo-{}", p.id()), egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

/// Paints `p`'s logo in `rect`.
pub(crate) fn paint_logo(ui: &Ui, p: Kind, rect: Rect) {
    let tex = logo(ui.ctx(), p);
    ui.painter().image(tex.id(), rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// `p`'s logo as an image `size` points square (for buttons).
pub(crate) fn logo_image(ctx: &egui::Context, p: Kind, size: f32) -> egui::Image<'static> {
    egui::Image::new(&logo(ctx, p)).fit_to_exact_size(vec2(size, size))
}

/// A limit summed over a provider's accounts: its label, the percent used
/// of all of them together (out of 100, each account counting by its
/// weight: `weight`), how many accounts have it, and when the first of
/// them resets.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Summed {
    pub(crate) label: String,
    pub(crate) used: f32,
    pub(crate) accounts: usize,
    pub(crate) next_reset: Option<i64>,
}

/// How much an account's limits count against its provider's others, by
/// its plan's multiplier over the base plan (Claude Pro, ChatGPT Plus).
/// A plan whose size isn't known counts as the smaller one it may be.
pub(crate) fn weight(a: &api::Account) -> f32 {
    let plan = a.plan.to_ascii_lowercase();
    match a.provider {
        // "Max 5x" (shown as Max), "Max 20x" (shown as Ultra), or "Max" from
        // before OAK told them apart. Their weekly allowances over Pro as
        // Anthropic states them since October 30, 2026 (claude.com/pricing,
        // the Help Center's Max and Ultra plan pages): Max 5x Pro every 5
        // hours and every week, Ultra 10x Pro every week (the "20x" of its
        // old name was per 5 hours, a window verified Ultra accounts no
        // longer have). Before, Oak used 3.5x and 6x, Anthropic's 2025
        // Sonnet 4 weekly hours (Table 1 of the class action complaint, Case
        // 3:26-cv-05763, June 2026), which no current page gives. Ultra's
        // 5-hour window on an account not yet verified is of a size
        // Anthropic doesn't state, and counts at the same weight.
        Kind::Claude if plan.starts_with("max") => if plan.ends_with("20x") { 10.0 } else { 5.0 },
        // Team seats: Premium 6.25x Pro, Standard 1.25x ("claude_team" from
        // before OAK told them apart counts as Standard).
        Kind::Claude if plan == "team premium" => 6.25,
        Kind::Claude if plan == "team standard" || plan == "claude_team" => 1.25,
        // ChatGPT's raw plan types: "pro" is Pro 20x ($200), "prolite" Pro
        // 5x ($100), "promax" a larger Pro; a Business premium seat 5x.
        Kind::Codex => match plan.as_str() {
            "pro" | "promax" => 20.0,
            p if p.ends_with("prolite") => 5.0,
            _ => 1.0,
        },
        _ => 1.0,
    }
}

/// Each limit's label summed over `limits` (one list per account, with its
/// weight), 5-hour then weekly, at most two. Only the shared
/// windows count: a model's own quota (Fable's week) isn't summed, so an
/// account without a 5-hour window (a verified Ultra) doesn't put its next
/// limit in that one's place. Each account's limits count as they hold
/// (`api::effective_limits`): its 5-hour window is full while its week is.
pub(crate) fn sum_limits<'a>(limits: impl IntoIterator<Item = (&'a [api::Limit], f32)>, now: i64) -> Vec<Summed> {
    // The weighted percents and the weights, beside `out`.
    let mut out: Vec<Summed> = vec![];
    let mut totals: Vec<(f32, f32)> = vec![];
    for (list, w) in limits {
        // As they hold: an account whose week is used up has no 5-hour room
        // either, however little of that window it used.
        let list = api::effective_limits(list, now);
        for l in list.iter().filter(|l| !l.model_scoped()).take(2) {
            // A limit whose reset has passed is unused again.
            let used = if l.resets_at.is_some_and(|r| r <= now) { 0.0 } else { l.percent.clamp(0.0, 100.0) };
            let reset = l.resets_at.filter(|&r| r > now);
            match out.iter().position(|s| s.label == l.label) {
                Some(i) => {
                    let s = &mut out[i];
                    totals[i].0 += used * w;
                    totals[i].1 += w;
                    s.accounts += 1;
                    s.next_reset = match (s.next_reset, reset) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                }
                None => {
                    out.push(Summed { label: l.label.to_string(), used, accounts: 1, next_reset: reset });
                    totals.push((used * w, w));
                }
            }
        }
    }
    for (s, (used, w)) in out.iter_mut().zip(totals) {
        s.used = if w > 0.0 { used / w } else { 0.0 };
    }
    // The shorter window first, whichever account came first.
    out.sort_by_key(|s| ["5h", "Week"].iter().position(|l| *l == s.label).unwrap_or(2));
    out.truncate(2);
    out
}

/// One Antigravity quota pool summed across accounts (`Gemini Models`,
/// `Claude and GPT models`, `Gemini 4 Argon`, ...).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SummedPool {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) limits: Vec<Summed>,
}

/// Sums Antigravity's per-pool limits across accounts, keeping each pool and
/// its `5h` and `Week` windows separate.
pub(crate) fn sum_antigravity_pools(accounts: &[crate::antigravity::AccountView], now: i64) -> Vec<SummedPool> {
    let mut order: Vec<(String, String, String)> = Vec::new();
    for a in accounts {
        for p in &a.pools {
            if !order.iter().any(|(id, ..)| id == &p.id) {
                order.push((p.id.clone(), p.name.clone(), p.description.clone()));
            }
        }
    }
    order
        .into_iter()
        .filter_map(|(id, name, description)| {
            let matching: Vec<(&[api::Limit], f32)> = accounts
                .iter()
                .filter_map(|a| a.pools.iter().find(|p| p.id == id).map(|p| (p.limits.as_slice(), weight(&a.account))))
                .collect();
            let limits = sum_limits(matching, now);
            (!limits.is_empty()).then_some(SummedPool { id, name, description, limits })
        })
        .collect()
}

/// What a provider box shows under its account count.
pub(crate) enum Shown {
    Limits(Vec<Summed>),
    /// Per-pool limits (Antigravity: Gemini Models, Claude and GPT models, Gemini 4 Argon).
    Pools(Vec<SummedPool>),
    /// Dollars left (when known), spent through Oak, all told, and why
    /// what is left couldn't be checked.
    Credits(Option<f64>, f64, Option<String>),
    /// Billed afterwards: spent through Oak, all told, and why the keys
    /// couldn't be checked.
    Spent(f64, Option<String>),
    Free,
    /// Not known yet.
    Loading,
    /// Nothing to sum: why.
    Note(&'static str),
}

/// Provider `p`'s box on Home: its name, "N accounts", what its accounts
/// have summed, its logo at the top right and a caret at the bottom
/// (`open`: its accounts show below). The size of an account box.
pub(crate) fn provider_box(ui: &mut Ui, t: &Theme, p: Kind, accounts: usize, shown: &Shown, open: bool, w: f32) -> egui::Response {
    let r = framed_box(ui, t, t.line, w, |ui| {
        let small = |s: &str, c: Color32| RichText::new(s.to_string()).small().color(c);
        // The name, and the logo level with it in the top right corner
        // (as far from the right edge as the text is from the left).
        ui.horizontal(|ui| {
            ui.set_height(14.0);
            ui.label(small(p.name(), t.ink2));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(logo_image(ui.ctx(), p, 14.0)));
        });
        let n = if accounts == 1 { "1 account".to_string() } else { format!("{accounts} accounts") };
        ui.label(small(&n, t.ink3));
        let w = ui.available_width();
        match shown {
            Shown::Limits(sums) => {
                for s in sums {
                    let full = s.used >= 90.0;
                    let reset = s.next_reset.map(|r| format!(", next resets in {}", crate::time::until(r))).unwrap_or_default();
                    let r = ui
                        .scope(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            kv(ui, t, &s.label, &format!("{}%", s.used.floor()), if full { t.error } else { t.ink });
                            meter(ui, t, w, s.used / 100.0, if full { t.error } else { t.accent });
                        })
                        .response;
                    let how = match p {
                        Kind::Claude => ", each plan counting by its size (Pro 1, Team Standard 1.25, Max 5, Team Premium 6.25, Ultra 10)",
                        Kind::Codex => ", each plan counting by its size (Plus 1, Pro 5x 5, Pro 20x 20)",
                        _ => "",
                    };
                    if p == Kind::Quick {
                        let reset = s.next_reset.map(|r| format!("; they reset in {}", crate::time::until(r))).unwrap_or_default();
                        r.on_hover_text(format!("{}% of Quick's monthly units used{reset}.", s.used.floor()));
                    } else {
                        r.on_hover_text(format!("{}% of the {} {} limits used, all together{how}{reset}.", s.used.floor(), s.accounts, s.label));
                    }
                }
            }
            Shown::Pools(pools) => {
                for (i, pool) in pools.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(5.0);
                    }
                    let cells: Vec<_> = pool
                        .limits
                        .iter()
                        .map(|s| {
                            let reset = match s.next_reset {
                                Some(at) => format!("Next reset in {}.", crate::time::until(at)),
                                None => "No upcoming reset time shown.".into(),
                            };
                            let tip = if s.accounts == 1 {
                                format!("{}% of {} ({}) used. {reset}", s.used.floor(), pool.name, s.label)
                            } else {
                                format!("{}% of the {} {} ({}) limits used, all together. {reset}", s.used.floor(), s.accounts, pool.name, s.label)
                            };
                            crate::composer::PoolMeter { label: &s.label, used: s.used, reset: s.next_reset, tip }
                        })
                        .collect();
                    crate::composer::pool_meters(ui, t, w, &pool.name, &pool.description, &cells);
                }
                ui.add_space(4.0);
            }
            Shown::Credits(left, spent, error) => {
                match (left, error) {
                    (Some(l), _) => kv(ui, t, "Available credits", &openrouter::dollars(*l), if *l < 1.0 { t.error } else { t.ink }),
                    (None, Some(e)) => kv(ui, t, "Available credits", "unknown", t.error).on_hover_text(e.as_str()),
                    (None, None) => kv(ui, t, "Available credits", "…", t.ink3),
                }
                .on_hover_text("Credits left on the keys' accounts, less what Oak spent since they were checked");
                kv(ui, t, "Credits spent", &openrouter::dollars(*spent), t.ink).on_hover_text("Spent through Oak, all time");
            }
            Shown::Spent(spent, error) => {
                match error {
                    Some(e) => kv(ui, t, "Billing", "key problem", t.error).on_hover_text(e.as_str()),
                    None => kv(ui, t, "Billing", "pay as you go", t.ink3),
                };
                kv(ui, t, "Spent through Oak", &openrouter::dollars(*spent), t.ink).on_hover_text("At the provider's listed rates, all time");
            }
            Shown::Free => {
                ui.label(small("free", t.ink3));
            }
            Shown::Loading => {
                ui.label(small("loading usage…", t.ink3));
            }
            Shown::Note(n) => {
                ui.label(small(n, t.ink3));
            }
        }
    })
    .response;
    // The caret, in the bottom padding.
    let resp = ui.interact(r.rect, Id::unique(("provider-box", p.id())), Sense::click());
    let lit = resp.hovered();
    if lit {
        ui.painter().rect_stroke(r.rect, 0.0, Stroke::new(1.0, t.ink3), egui::StrokeKind::Inside);
    }
    chevron_v(ui.painter(), egui::pos2(r.rect.center().x, r.rect.bottom() - 4.5), open, if lit { t.ink } else { t.ink3 });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What `p`'s accounts add up to, for its box.
pub(crate) fn shown(p: Kind) -> Shown {
    let now = api::now_ms();
    match p.metered() {
        Metered::Free => Shown::Free,
        Metered::Spent => match crate::musecode::account() {
            Some(a) => Shown::Spent(a.spent, a.error),
            None => Shown::Loading,
        },
        Metered::Credits if p == Kind::Refuseless => match crate::refuseless::account() {
            Some(a) => Shown::Credits(a.left, a.spent, a.error),
            None => Shown::Loading,
        },
        Metered::Credits => match openrouter::account() {
            Some(a) => Shown::Credits(a.left, a.spent, a.error),
            None => Shown::Loading,
        },
        // Quick's logins: their months, as `user-info` last read them, averaged.
        Metered::Limits if p == Kind::Quick => {
            let all = crate::quick::accounts();
            let read: Vec<_> = all.iter().filter_map(|a| a.usage.as_ref()).collect();
            if read.is_empty() {
                return match () {
                    _ if !all.is_empty() && all.iter().all(|a| a.usage_error.is_some()) => Shown::Note("usage unavailable"),
                    _ => Shown::Loading,
                };
            }
            // A month whose reset has passed is unused again.
            let used_of = |u: &crate::quick::usage::Usage| match u.month_resets_at {
                Some(r) if r <= now => 0.0,
                _ => u.month_percent,
            };
            let used = read.iter().map(|u| used_of(u)).sum::<f32>() / read.len() as f32;
            let next_reset = read.iter().filter_map(|u| u.month_resets_at).filter(|&r| r > now).min();
            Shown::Limits(vec![Summed { label: "Month".into(), used, accounts: read.len(), next_reset }])
        }
        Metered::Limits if p == Kind::Antigravity => {
            let all = crate::antigravity::accounts_detailed();
            let pools = sum_antigravity_pools(&all, now);
            match () {
                _ if !pools.is_empty() => Shown::Pools(pools),
                _ if !all.is_empty() && all.iter().all(|a| a.account.fetched) => Shown::Note("usage unavailable"),
                _ => Shown::Loading,
            }
        }
        Metered::Limits => {
            let all: Vec<api::Account> = match p {
                Kind::Codex => codex::accounts().into_iter().map(|(_, a)| a).collect(),
                _ => api::accounts(),
            };
            // API keys have no limits.
            let plans: Vec<&api::Account> = all.iter().filter(|a| !a.api_key).collect();
            if plans.is_empty() {
                return Shown::Note("API keys, pay as you go");
            }
            let sums = sum_limits(plans.iter().map(|a| (a.limits.as_slice(), weight(a))), now);
            match () {
                _ if !sums.is_empty() => Shown::Limits(sums),
                _ if plans.iter().all(|a| a.fetched) => Shown::Note("usage unavailable"),
                _ => Shown::Loading,
            }
        }
    }
}

/// How many accounts `p` has.
pub(crate) fn account_count(p: Kind) -> usize {
    match p {
        Kind::Claude => api::accounts().len(),
        Kind::Codex => codex::accounts().len(),
        Kind::Antigravity => crate::antigravity::accounts().len(),
        Kind::OpenRouter => openrouter::accounts().len(),
        Kind::NodeClub => crate::nodeclub::accounts().len(),
        Kind::Freebuff => crate::freebuff::accounts().len(),
        Kind::Refuseless => crate::refuseless::accounts().len(),
        Kind::MuseCode => crate::musecode::accounts().len(),
        Kind::Quick => crate::quick::accounts().len(),
        Kind::Local => local::on() as usize,
        // (No accounts: its plugin has a page of its own.)
        Kind::Plugin => 0,
    }
}

/// Paints `color` fading in over `rect`, from none at its top to full at
/// its bottom (a list running out under a pinned button).
pub(crate) fn fade(p: &egui::Painter, rect: Rect, color: Color32) {
    let mut mesh = egui::Mesh::default();
    let clear = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 0);
    mesh.colored_vertex(rect.left_top(), clear);
    mesh.colored_vertex(rect.right_top(), clear);
    mesh.colored_vertex(rect.left_bottom(), color);
    mesh.colored_vertex(rect.right_bottom(), color);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(label: &'static str, percent: f32, resets_at: Option<i64>) -> api::Limit {
        api::Limit { label, percent, resets_at }
    }

    /// Five accounts used up on the 5-hour limit are 100% of 100%.
    #[test]
    fn limits_add_up_over_the_accounts() {
        let now = 1_000;
        let lists: Vec<Vec<api::Limit>> = (0..5).map(|i| vec![limit("5h", 100.0, Some(now + 10 + i)), limit("Week", 20.0, Some(now + 100))]).collect();
        let s = sum_limits(lists.iter().map(|l| (l.as_slice(), 1.0)), now);
        assert_eq!(s[0], Summed { label: "5h".into(), used: 100.0, accounts: 5, next_reset: Some(now + 10) });
        assert_eq!((s[1].used, s[1].accounts), (20.0, 5));
        // A reset that has passed counts as unused.
        let past = [vec![limit("5h", 80.0, Some(now - 1))], vec![limit("5h", 30.0, None)]];
        let s = sum_limits(past.iter().map(|l| (l.as_slice(), 1.0)), now);
        assert_eq!((s[0].used, s[0].accounts, s[0].next_reset), (15.0, 2, None));
    }

    /// Accounts count by their plans' multipliers: a used-up Max (5x) beside
    /// an unused Pro is 5/6 used.
    #[test]
    fn plans_count_by_their_multipliers() {
        let lists = [(vec![limit("5h", 100.0, None)], 5.0), (vec![limit("5h", 0.0, None)], 1.0)];
        let s = sum_limits(lists.iter().map(|(l, w)| (l.as_slice(), *w)), 0);
        assert!((s[0].used - 500.0 / 6.0).abs() < 1e-3);
        let w = |provider, plan: &str| weight(&api::Account { provider, plan: plan.into(), ..Default::default() });
        assert_eq!([w(Kind::Claude, "Max 20x"), w(Kind::Claude, "Max 5x"), w(Kind::Claude, "Max"), w(Kind::Claude, "Pro")], [10.0, 5.0, 5.0, 1.0]);
        assert_eq!([w(Kind::Claude, "Team Premium"), w(Kind::Claude, "Team Standard"), w(Kind::Claude, "claude_team")], [6.25, 1.25, 1.25]);
        assert_eq!(
            [oak_core::claude::team_seat("team_tier_1", "default_claude_max_5x"), oak_core::claude::team_seat("", "default_raven"), oak_core::claude::team_seat("", "default_claude_max_5x"), oak_core::claude::team_seat("team_standard", "")],
            ["Team Premium", "Team Standard", "Team Premium", "Team Standard"]
        );
        assert_eq!([w(Kind::Codex, "Pro"), w(Kind::Codex, "Prolite"), w(Kind::Codex, "Self_serve_business_prolite"), w(Kind::Codex, "Plus")], [20.0, 5.0, 5.0, 1.0]);
    }

    /// An account whose week is used up counts as full on the summed 5-hour
    /// line too (johnny's Max at 0% of 5 hours, 100% of the week, beside a
    /// Pro at 20%), its reset the week's; at 99% of the week, and with only
    /// Fable's week used up, its 5-hour window counts as read. A verified
    /// Ultra with its week used up adds nothing to the 5-hour line.
    #[test]
    fn a_used_up_week_fills_the_summed_five_hour_line() {
        let (now, five, week) = (1_000, Some(2_000), Some(9_000));
        let max = |w: f32, fable: f32| vec![limit("5h", 0.0, five), limit("Week", w, week), limit("Fable wk", fable, week)];
        let pro = vec![limit("5h", 20.0, Some(3_000)), limit("Week", 10.0, week)];
        let s = sum_limits([(max(100.0, 0.0).as_slice(), 5.0), (pro.as_slice(), 1.0)], now);
        assert_eq!(s[0].label, "5h");
        assert!((s[0].used - 520.0 / 6.0).abs() < 1e-3);
        assert_eq!(s[0].next_reset, Some(3_000));
        assert!((s[1].used - 510.0 / 6.0).abs() < 1e-3);
        // After the 5-hour reset, before the week's: still full.
        let s = sum_limits([(max(100.0, 0.0).as_slice(), 5.0)], 2_500);
        assert_eq!((s[0].used, s[0].next_reset), (100.0, week));
        for (w, fable) in [(99.0, 0.0), (40.0, 100.0)] {
            let s = sum_limits([(max(w, fable).as_slice(), 5.0), (pro.as_slice(), 1.0)], now);
            assert!((s[0].used - 20.0 / 6.0).abs() < 1e-3);
        }
        let ultra = vec![limit("Week", 100.0, week)];
        let s = sum_limits([(ultra.as_slice(), 10.0), (pro.as_slice(), 1.0)], now);
        assert_eq!(s.iter().map(|s| (s.label.as_str(), s.accounts)).collect::<Vec<_>>(), [("5h", 1), ("Week", 2)]);
        assert_eq!(s[0].used, 20.0);
    }

    /// A verified Ultra account has no 5-hour window: listed first, its
    /// Fable week doesn't take the 5-hour line's place, the 5-hour line
    /// (still first) is the other accounts' alone, and its week counts 10x.
    #[test]
    fn an_account_without_a_five_hour_window_sums_its_week_only() {
        let ultra = vec![limit("Week", 50.0, None), limit("Fable wk", 100.0, None)];
        let pro = vec![limit("5h", 20.0, None), limit("Week", 6.0, None)];
        let s = sum_limits([(ultra.as_slice(), 10.0), (pro.as_slice(), 1.0)], 0);
        assert_eq!(s.iter().map(|s| (s.label.as_str(), s.accounts)).collect::<Vec<_>>(), [("5h", 1), ("Week", 2)]);
        assert_eq!(s[0].used, 20.0);
        assert!((s[1].used - 506.0 / 11.0).abs() < 1e-3);
    }

    #[test]
    fn antigravity_pools_sum_independently() {
        let now = 1_000;
        let pool = |id: &str, name: &str, limits| crate::antigravity::QuotaPool { id: id.into(), name: name.into(), description: String::new(), limits };
        let acct = |id: &str, pools| crate::antigravity::AccountView {
            id: id.into(),
            account: api::Account { provider: Kind::Antigravity, fetched: true, ..Default::default() },
            pools,
        };
        let a1 = acct(
            "a1",
            vec![
                pool("gemini", "Gemini Models", vec![limit("5h", 80.0, Some(now + 100)), limit("Week", 20.0, Some(now + 900))]),
                pool("3p", "Claude and GPT models", vec![limit("5h", 0.0, Some(now + 100)), limit("Week", 100.0, Some(now + 900))]),
                pool("argon", "Gemini 4 Argon", vec![limit("Week", 10.0, Some(now + 900))]),
            ],
        );
        let a2 = acct(
            "a2",
            vec![
                pool("gemini", "Gemini Models", vec![limit("5h", 20.0, Some(now + 200)), limit("Week", 40.0, Some(now + 800))]),
                pool("3p", "Claude and GPT models", vec![limit("5h", 0.0, Some(now + 200)), limit("Week", 0.0, Some(now + 800))]),
            ],
        );
        let summed = sum_antigravity_pools(&[a1, a2], now);
        assert_eq!(summed.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["gemini", "3p", "argon"]);
        assert_eq!((summed[0].limits[0].used, summed[0].limits[1].used), (50.0, 30.0));
        // a1's 3p weekly at 100% fills a1's 3p 5h (not Gemini's!), averaging 50% with a2's 0%.
        assert_eq!((summed[1].limits[0].used, summed[1].limits[1].used), (50.0, 50.0));
        assert_eq!((summed[2].limits.len(), summed[2].limits[0].accounts, summed[2].limits[0].used), (1, 1, 10.0));
    }

    #[test]
    fn antigravity_pool_meters_align_and_never_overlap() {
        let (ctx, t) = crate::app_hover_test::test_ctx(true, true);
        let now = api::now_ms();
        let (five_reset, week_reset) = (now + 5 * 60_000, now + (2 * 24 + 21) * 3_600_000 + 30 * 60_000);
        let pool = |id: &str, name: &str, limits| crate::antigravity::QuotaPool { id: id.into(), name: name.into(), description: String::new(), limits };
        let v = crate::antigravity::AccountView {
            id: "a1".into(),
            account: api::Account { provider: Kind::Antigravity, name: "Antigravity".into(), email: "u@example.com".into(), plan: "Google AI Pro".into(), fetched: true, ..Default::default() },
            pools: vec![
                pool("gemini", "Gemini Models", vec![limit("5h", 89.0, Some(five_reset)), limit("Week", 25.0, Some(week_reset))]),
                pool("3p", "Claude and GPT models", vec![limit("5h", 0.0, Some(five_reset)), limit("Week", 100.0, Some(week_reset))]),
                pool("argon", "Gemini 4 Argon", vec![limit("Week", 0.0, None)]),
            ],
        };
        let mut time = 0.0;
        let out = crate::app_hover_test::run_frame(&ctx, vec2(320.0, 400.0), &mut time, 0.05, vec![], |ui| {
            crate::composer::antigravity_panel(ui, &t, &v, None, crate::composer::BOX_W);
        });
        let texts = crate::app_hover_test::painted(&out);
        let rect_of = |s: &str| texts.iter().find(|(text, _)| text == s).map(|(_, r)| *r).unwrap_or_else(|| panic!("missing {s:?} in {texts:?}"));
        let gemini = rect_of("Gemini Models");
        let pct_5h = rect_of("89%");
        let pct_wk = rect_of("25%");
        assert!((pct_5h.center().y - pct_wk.center().y).abs() < 0.5, "5h and Week must share a baseline: {pct_5h:?} vs {pct_wk:?}");
        assert!(gemini.bottom() <= pct_5h.top(), "Gemini heading overlaps its 5h row: {gemini:?} vs {pct_5h:?}");
        let (countdown_5h, countdown_week) = ("5m", "2d 21h");
        let reset_5h = rect_of(countdown_5h);
        let reset_week = rect_of(countdown_week);
        // Check the text origins: glyph ink bounds differ between a short and a long countdown.
        let text_y = |s| out.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == s => Some(t.pos.y),
            _ => None,
        }).unwrap();
        assert!((text_y(countdown_5h) - text_y(countdown_week)).abs() < 0.5);
        assert!(reset_5h.right() < reset_week.left());

        let third_party = rect_of("Claude and GPT models");
        assert!(reset_5h.bottom() <= third_party.top());
        // The blocked 5h column shows 100% and the weekly countdown, not its own reset.
        assert_eq!(texts.iter().filter(|(s, _)| s == "100%").count(), 2);
        assert_eq!(texts.iter().filter(|(s, _)| s == countdown_5h).count(), 1);
        assert_eq!(texts.iter().filter(|(s, _)| s == countdown_week).count(), 3);
        rect_of("No reset shown");

        let argon = rect_of("Gemini 4 Argon");
        let argon_wk = texts.iter().filter(|(text, _)| text == "Week").map(|(_, r)| *r).max_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
        assert!(argon.bottom() <= argon_wk.top(), "Argon heading overlaps its Week row: {argon:?} vs {argon_wk:?}");
    }
}
