mod support;

use std::sync::Once;

use chrono_tz::Tz;
use gpui::{TestAppContext, VisualTestContext};
use paralog::settings::SettingsStore;
use support::{Fixture, click, open_workspace};

/// Sets the computer, for every test in this process, in New York, as a traveller from
/// Beijing finds it on arrival. The system reads the time zone from `TZ` before anything
/// else does.
fn in_new_york() {
    static ARRIVED: Once = Once::new();
    // SAFETY: every test sets the variable here first, before any thread of its own reads
    // the environment.
    ARRIVED.call_once(|| unsafe { std::env::set_var("TZ", "America/New_York") });
}

fn shows(selector: &str, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

fn zone(name: &str) -> Tz {
    name.parse().expect("the zone is in the IANA database")
}

#[gpui::test]
fn the_secondary_zone_shows_while_its_clocks_differ_from_the_device(cx: &mut TestAppContext) {
    in_new_york();
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    assert_eq!(paralog::time_zone::device(), zone("America/New_York"));
    assert!(shows("log-date-0", cx));
    assert!(!shows("log-secondary-date-0", cx));

    let set = |secondary: Option<Tz>, cx: &mut VisualTestContext| {
        workspace.update(cx, |_, cx| {
            paralog::settings::update(cx, |settings| settings.secondary_time_zone = secondary)
        });
        cx.run_until_parked();
    };
    set(Some(zone("Asia/Shanghai")), cx);
    assert!(shows("log-date-0", cx));
    assert!(shows("log-secondary-date-0", cx));

    // Toronto keeps New York's time, so its clocks tell nothing new.
    set(Some(zone("America/Toronto")), cx);
    assert!(!shows("log-secondary-date-0", cx));

    set(None, cx);
    assert!(!shows("log-secondary-date-0", cx));
}

#[gpui::test]
fn the_secondary_zone_is_picked_in_the_settings(cx: &mut TestAppContext) {
    in_new_york();
    let fixture = Fixture::project();
    let (_workspace, cx) = open_workspace(&fixture, cx);
    cx.simulate_keystrokes("cmd-,");
    click("settings-category-system", cx);
    assert!(shows("settings-device-time-zone", cx));

    click("settings-secondary-time-zone", cx);
    cx.simulate_input("Shanghai");
    cx.run_until_parked();
    assert!(shows("picker-option-0", cx));
    assert!(
        !shows("picker-option-1", cx),
        "only Beijing is called Shanghai"
    );
    cx.simulate_keystrokes("enter");
    click("button-settings-confirm", cx);

    let written = SettingsStore::load(fixture.settings_file())
        .unwrap()
        .settings()
        .secondary_time_zone;
    assert_eq!(written, Some(zone("Asia/Shanghai")));
    assert!(shows("log-secondary-date-0", cx));

    cx.simulate_keystrokes("cmd-,");
    click("settings-category-system", cx);
    click("settings-secondary-time-zone", cx);
    cx.simulate_input("无");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    click("button-settings-confirm", cx);
    let written = SettingsStore::load(fixture.settings_file())
        .unwrap()
        .settings()
        .secondary_time_zone;
    assert_eq!(written, None);
    assert!(!shows("log-secondary-date-0", cx));
}
