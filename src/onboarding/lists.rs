use slint::{ModelRc, SharedString, VecModel};

use arcana::import::FaugusEntry;
use arcana::model::GameKind;
use arcana::steam_library::InstalledGame;

use crate::OnboardingChoice;

pub(super) fn kind_label(kind: GameKind) -> &'static str {
    match kind {
        GameKind::Steam => "Steam",
        GameKind::Umu => "Windows",
        GameKind::Native => "Linux",
        GameKind::Epic => "Epic",
    }
}

pub(super) fn list_query_matches(query: &str, title: &str, detail: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let needle = query.to_lowercase();
    title.to_lowercase().contains(&needle)
        || (!detail.is_empty() && detail.to_lowercase().contains(&needle))
}

pub(super) fn toggle_shown(
    checked: &mut [bool],
    query: &str,
    titles: &[String],
    details: &[String],
) {
    let shown: Vec<usize> = titles
        .iter()
        .zip(details.iter())
        .enumerate()
        .filter(|(_, (title, detail))| list_query_matches(query, title, detail))
        .map(|(index, _)| index)
        .collect();
    if shown.is_empty() {
        return;
    }
    let all_checked = shown
        .iter()
        .all(|index| checked.get(*index).copied().unwrap_or(false));
    for index in shown {
        if let Some(slot) = checked.get_mut(index) {
            *slot = !all_checked;
        }
    }
}

pub(super) fn shown_all_checked(
    checked: &[bool],
    query: &str,
    titles: &[String],
    details: &[String],
) -> bool {
    let mut any = false;
    for (index, (title, detail)) in titles.iter().zip(details.iter()).enumerate() {
        if !list_query_matches(query, title, detail) {
            continue;
        }
        any = true;
        if !checked.get(index).copied().unwrap_or(false) {
            return false;
        }
    }
    any
}

pub(super) fn faugus_labels(entries: &[FaugusEntry]) -> (Vec<String>, Vec<String>) {
    let titles = entries.iter().map(|entry| entry.title.clone()).collect();
    let details = entries
        .iter()
        .map(|entry| kind_label(entry.kind).to_string())
        .collect();
    (titles, details)
}

pub(super) fn steam_labels(entries: &[InstalledGame]) -> (Vec<String>, Vec<String>) {
    let titles = entries.iter().map(|entry| entry.name.clone()).collect();
    let details = vec![String::new(); entries.len()];
    (titles, details)
}

pub(super) fn filtered_choices(
    query: &str,
    titles: &[String],
    details: &[String],
    checked: &[bool],
) -> ModelRc<OnboardingChoice> {
    ModelRc::new(VecModel::from(
        titles
            .iter()
            .zip(details.iter())
            .zip(checked.iter())
            .enumerate()
            .filter(|(_, ((title, detail), _))| list_query_matches(query, title, detail))
            .map(|(index, ((title, detail), is_checked))| OnboardingChoice {
                title: SharedString::from(title.as_str()),
                detail: SharedString::from(detail.as_str()),
                checked: *is_checked,
                source_index: index as i32,
            })
            .collect::<Vec<_>>(),
    ))
}

#[cfg(test)]
mod tests {
    use super::{list_query_matches, shown_all_checked, toggle_shown};

    #[test]
    fn query_matches_title_and_detail_ignoring_case() {
        assert!(list_query_matches("", "AION 2", "Steam"));
        assert!(list_query_matches("   ", "AION 2", "Steam"));
        assert!(list_query_matches("aion", "AION 2", "Steam"));
        assert!(list_query_matches("WINDOWS", "True Bond", "Windows"));
        assert!(!list_query_matches("portal", "AION 2", "Steam"));
        assert!(!list_query_matches("linux", "Portal 2", ""));
    }

    #[test]
    fn select_shown_only_toggles_visible_rows() {
        let titles = vec!["AION 2".into(), "Portal 2".into(), "Bond".into()];
        let details = vec!["Steam".into(), "Windows".into(), "Linux".into()];
        let mut checked = vec![true, false, true];

        toggle_shown(&mut checked, "windows", &titles, &details);
        assert_eq!(checked, vec![true, true, true]);
        assert!(shown_all_checked(&checked, "windows", &titles, &details));

        toggle_shown(&mut checked, "windows", &titles, &details);
        assert_eq!(checked, vec![true, false, true]);
        assert!(!shown_all_checked(&checked, "windows", &titles, &details));

        toggle_shown(&mut checked, "missing", &titles, &details);
        assert_eq!(checked, vec![true, false, true]);
        assert!(!shown_all_checked(&checked, "missing", &titles, &details));

        toggle_shown(&mut checked, "", &titles, &details);
        assert_eq!(checked, vec![true, true, true]);
        toggle_shown(&mut checked, "", &titles, &details);
        assert_eq!(checked, vec![false, false, false]);
    }
}
