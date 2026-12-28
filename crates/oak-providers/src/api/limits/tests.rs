use crate::api::{self, Auth, Limit, Provider, Stored};
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;

fn account(id: u64, five: f32, week: f32, fable: f32) -> Stored {
    let mut a = Stored::new(id, Auth::Oauth { access: "access".into(), refresh: "refresh".into(), expires_at: NOW + HOUR });
    a.limits = report(five, week, fable);
    a
}

fn report(five: f32, week: f32, fable: f32) -> Vec<Limit> {
    // Actual November 2026 report shape: Fable's id is null, and only
    // display_name identifies the model. Its quota has no top-level window.
    api::read_limits(&json!({
        "five_hour": {"utilization":five,"resets_at":"2027-01-16T09:00:00Z"},
        "seven_day": {"utilization":week,"resets_at":"2027-01-20T09:00:00Z"},
        "limits": [
            {"kind":"session","percent":five,"scope":null},
            {"kind":"weekly_all","percent":week,"scope":null},
            {"kind":"weekly_scoped","percent":fable,"resets_at":"2027-01-20T09:00:00Z",
             "scope":{"model":{"id":null,"display_name":"Fable"},"surface":null}}
        ]
    }))
}

#[test]
fn fable_quota_does_not_consume_other_models_room() {
    let mut list = vec![account(0, 2.0, 64.0, 100.0)];
    list.extend((1..4).map(|i| account(i, 100.0, 40.0, 50.0)));
    for m in ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"] {
        let c = api::candidates_for(&list, m, NOW);
        assert_eq!(c.iter().map(|c| c.usable).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!(c[0].left, 36.0);
        crate::rotation::used(Provider::Claude, m, "1", HOUR, NOW);
        assert_eq!(crate::rotation::pick(Provider::Claude, m, &c, NOW, true).as_deref(), Some("1"));
        assert_eq!(crate::rotation::pick(Provider::Claude, m, &c, NOW, false).as_deref(), Some("0"));
    }
    for m in ["claude-fable-5-2", "claude-mythos-5-2"] {
        assert!(api::candidates_for(&list, m, NOW).iter().all(|c| !c.usable));
    }
    assert!(list[0].limits.iter().any(|l| l.label == "Fable wk" && l.percent == 100.0));
    list[0].limits[0].percent = 100.0;
    assert!(api::candidates_for(&list, "claude-sonnet-5-5", NOW).iter().all(|c| !c.usable));
}

#[test]
fn refusals_are_per_family_and_per_account_and_survive_restart() {
    let mut a = account(0, 2.0, 64.0, 30.0);
    a.refuse("claude-fable-5-2", "", NOW + HOUR, NOW);
    for m in ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"] {
        assert_eq!(a.blocked_for(m, NOW), 0);
    }
    assert_eq!(a.blocked_for("claude-fable-5-2", NOW), NOW + HOUR);
    assert_eq!(account(1, 2.0, 64.0, 30.0).blocked_for("claude-fable-5-2", NOW), 0);
    let mut loaded: Stored = serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
    assert_eq!(loaded.blocked_for("claude-fable-5-2", NOW), NOW + HOUR);
    assert_eq!(loaded.blocked_for("claude-opus-5-5", NOW), 0);
    // Both shared windows below 100 do NOT clear a model quota refusal.
    let shared = report(2.0, 64.0, 30.0)[..2].to_vec();
    assert_eq!(loaded.take_limits(shared, NOW + 1, NOW), (false, false));
    assert_eq!(loaded.take_limits(report(2.0, 64.0, 100.0), NOW + 1, NOW), (false, false));
    assert_eq!(loaded.take_limits(report(2.0, 64.0, 10.0), NOW - 1, NOW), (false, false));
    assert_eq!(loaded.take_limits(report(2.0, 64.0, 10.0), NOW + 1, NOW), (true, true));
    assert_eq!(loaded.blocked_for("claude-fable-5-2", NOW), 0);
    a.refuse("claude-fable-5-2", "five_hour", NOW + HOUR, NOW);
    assert_eq!(a.blocked_for("claude-sonnet-5-5", NOW), NOW + HOUR);
}


/// The 5-hour and weekly percents and resets of `limits`, as they hold.
fn held(limits: &[Limit], now: i64) -> Vec<(&'static str, f32, Option<i64>)> {
    api::effective_limits(limits, now).iter().map(|l| (l.label, l.percent, l.resets_at)).collect()
}

/// An account whose week is used up has no 5-hour room either, whatever
/// that window reads, until the week resets: at 99% of the week the 5-hour
/// window reads as it is. The readings themselves are left as sent.
#[test]
fn a_used_up_week_holds_the_five_hour_window_until_it_resets() {
    let (five, week) = (Some(1_800_000_000_000 + 2 * HOUR), Some(1_800_000_000_000 + 50 * HOUR));
    let reading = |five_pct: f32, week_pct: f32, fable: f32| {
        vec![
            Limit { label: "5h", percent: five_pct, resets_at: five },
            Limit { label: "Week", percent: week_pct, resets_at: week },
            Limit { label: "Fable wk", percent: fable, resets_at: week },
        ]
    };
    // Week at 100% (as johnny's Max read, 0% of its 5 hours): both full,
    // the 5-hour one until the week's reset.
    let full = reading(0.0, 100.0, 30.0);
    assert_eq!(held(&full, NOW), [("5h", 100.0, week), ("Week", 100.0, week), ("Fable wk", 30.0, week)]);
    assert!(api::five_hour_held_by_week(&full, NOW));
    assert_eq!(full[0].percent, 0.0);
    // Past the 5-hour window's own reset it stays full.
    assert_eq!(held(&full, NOW + 3 * HOUR)[0], ("5h", 100.0, week));
    // Once the week has reset, the 5-hour window is its own again.
    assert_eq!(held(&full, NOW + 51 * HOUR)[0], ("5h", 0.0, five));
    // At 99% of the week, nothing changes.
    let almost = reading(3.0, 99.0, 30.0);
    assert_eq!(held(&almost, NOW), [("5h", 3.0, five), ("Week", 99.0, week), ("Fable wk", 30.0, week)]);
    assert!(!api::five_hour_held_by_week(&almost, NOW));
    // Fable's own week used up holds Fable alone: the shared 5-hour window
    // reads as it is.
    let fable = reading(3.0, 40.0, 100.0);
    assert_eq!(held(&fable, NOW)[0], ("5h", 3.0, five));
    assert!(!api::five_hour_held_by_week(&fable, NOW));
    // A 5-hour window already full past the week's reset holds to its own.
    let later = vec![Limit { label: "5h", percent: 100.0, resets_at: Some(NOW + 60 * HOUR) }, Limit { label: "Week", percent: 100.0, resets_at: week }];
    assert_eq!(held(&later, NOW)[0], ("5h", 100.0, Some(NOW + 60 * HOUR)));
    assert!(!api::five_hour_held_by_week(&later, NOW));
    // A verified Ultra has no 5-hour window, and isn't given one.
    let ultra = vec![Limit { label: "Week", percent: 100.0, resets_at: week }];
    assert_eq!(held(&ultra, NOW), [("Week", 100.0, week)]);
}


#[test]
fn cutoff_is_inclusive_per_account_and_shared_across_models() {
    let cutoff = super::UsageCutoff::new(95.0, 97.0);
    let five = account(0, 95.0, 96.99, 98.0);
    let week = account(1, 94.99, 97.0, 0.0);
    let both = account(2, 95.0, 97.0, 0.0);
    let reset_five = five.limits[0].resets_at.unwrap();
    let reset_week = week.limits[1].resets_at.unwrap();
    assert_eq!(five.cutoff_windows(NOW, cutoff), [reset_five, 0]);
    assert_eq!(week.cutoff_windows(NOW, cutoff), [0, reset_week]);
    assert_eq!(both.cutoff_windows(NOW, cutoff), [reset_five, reset_week]);
    assert_eq!(both.cutoff_windows(reset_five, cutoff), [0, reset_week]);
    assert_eq!(both.cutoff_windows(reset_week, cutoff), [0, 0]);
    assert_eq!(both.cutoff_windows(NOW, None), [0, 0]);
    assert_eq!(account(3, 94.99, 96.99, 100.0).cutoff_windows(NOW, cutoff), [0, 0]);
    let mut ultra = week.clone();
    ultra.limits.remove(0);
    assert_eq!(ultra.cutoff_windows(NOW, cutoff), [0, reset_week]);
    ultra.auth = Auth::ApiKey { key: "test".into() };
    assert_eq!(ultra.cutoff_windows(NOW, cutoff), [0, 0]);
    let tighter = cutoff.unwrap().tighten(super::UsageCutoff::new(90.0, 99.0).unwrap());
    assert_eq!(account(4, 90.0, 97.0, 0.0).cutoff_windows(NOW, Some(tighter)), [reset_five, reset_week]);
    assert!(super::UsageCutoff::new(f32::NAN, 97.0).is_none());
    assert!(super::UsageCutoff::new(95.0, 100.01).is_none());
}

#[test]
fn cutoff_survives_partial_readings_stale_replies_and_restart() {
    let cutoff = super::UsageCutoff::new(95.0, 97.0);
    let mut a = account(0, 95.0, 97.0, 99.0);
    a.usage_at = NOW;
    let held = a.cutoff_windows(NOW, cutoff);
    let mut partial = report(5.0, 0.0, 2.0);
    partial.remove(1);
    a.preserve_cutoffs(&mut partial, NOW, NOW, cutoff);
    a.limits = partial;
    assert_eq!(a.cutoff_windows(NOW, cutoff), held);
    let mut loaded: Stored = serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
    assert_eq!(loaded.cutoff_windows(NOW, cutoff), held);
    assert_eq!(loaded.limits.len(), 2);
    let mut fresh = report(2.0, 5.0, 3.0);
    loaded.preserve_cutoffs(&mut fresh, NOW + 1, NOW + 2, cutoff);
    loaded.limits = fresh;
    assert_eq!(loaded.cutoff_windows(NOW + 2, cutoff), [0, 0]);
}
