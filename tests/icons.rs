use std::process::Command;

use tucci::app::Focus;
use tucci::icons::Icons;
use tucci::sanitize::clean;
use tucci::status::Status::{self, *};
use tucci::text::width;
use tucci::thread::EntryKind;

const STATUSES: [Status; 15] = [
    PendingApproval,
    AwaitingInput,
    NeedsYou,
    GuestRequest,
    Connecting,
    Reconnecting,
    Offline,
    SettingUp,
    Working,
    Limited,
    Waiting,
    Failed,
    PlanReady,
    Completed,
    Idle,
];

/// Every symbol of a set: those drawn alone, and those that bring their own space.
fn all(icons: Icons) -> (Vec<char>, Vec<&'static str>) {
    let mut alone = vec![icons.project(true), icons.project(false)];
    alone.extend(STATUSES.map(|status| icons.status(status)));
    let mut prefixes = vec![icons.pinned(), icons.new_chat(), icons.disconnected()];
    prefixes.extend(
        [
            Focus::Sidebar,
            Focus::Chat,
            Focus::Request,
            Focus::Composer,
            Focus::Terminal,
        ]
        .map(|focus| icons.pane(focus)),
    );
    prefixes.extend(
        [
            EntryKind::User,
            EntryKind::Queued,
            EntryKind::Assistant,
            EntryKind::Reasoning,
            EntryKind::Plan,
            EntryKind::Tasks,
            EntryKind::Error,
        ]
        .map(|kind| icons.role(kind)),
    );
    (alone, prefixes)
}

#[test]
fn every_nerd_icon_is_one_private_cell_apart_from_the_text() {
    let (alone, prefixes) = all(Icons::Nerd);
    let prefixed = prefixes.iter().map(|prefix| {
        let icon = prefix.strip_suffix(' ').expect("a space after the icon");
        assert_eq!(icon.chars().count(), 1, "{prefix:?}");
        icon.chars().next().unwrap()
    });
    for icon in alone.iter().copied().chain(prefixed) {
        assert!(('\u{e000}'..='\u{f8ff}').contains(&icon), "{icon:?}");
        let icon = icon.to_string();
        assert_eq!((width(&icon), clean(&icon)), (1, icon.clone()), "{icon:?}");
    }
}

#[test]
fn the_fallback_needs_no_private_character() {
    let (alone, prefixes) = all(Icons::Unicode);
    for icon in &alone {
        assert_eq!(width(&icon.to_string()), 1, "{icon:?}");
    }
    let text: String = alone.into_iter().chain(prefixes.concat().chars()).collect();
    assert!(!text.contains(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c >= '\u{f0000}'));
}

/// Standard input is not a terminal here, so a valid choice gets as far as that complaint.
#[test]
fn the_set_is_chosen_by_option_or_environment() {
    let run = |option: Option<&str>, variable: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tucci"));
        command.env_remove("TUCCI_ICONS");
        command.args(option.map(|value| format!("--icons={value}")));
        command.envs(variable.map(|value| ("TUCCI_ICONS", value)));
        let output = command.output().unwrap();
        String::from_utf8(output.stderr).unwrap()
    };
    for (option, variable) in [
        (None, None),
        (Some("nerd"), None),
        (Some("unicode"), None),
        (None, Some("unicode")),
    ] {
        let error = run(option, variable);
        assert!(error.contains("terminal interativo"), "{error}");
    }
    for (option, variable) in [(Some("hack"), None), (None, Some("hack"))] {
        let error = run(option, variable);
        assert!(error.contains("nerd, unicode"), "{error}");
    }
}
