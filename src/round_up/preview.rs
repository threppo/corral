//! The "Sort the desktop now" preview (round-up-spec 4): the plan as dialog text.
//!
//! The text is generated from the plan that will be applied, so what the user reviews is exactly
//! what runs. There are no per-row choices: to exclude an icon, cancel and adjust a rule.

use super::model::Destination;
use super::plan::{Plan, PlanStatus};
use crate::dialog::{Checkbox, DialogRow, DialogSpec, RowKind};

pub const TITLE: &str = "Sort the desktop now";
pub const INCLUDE_MANUAL: &str = "Include icons I placed myself";

/// Build the dialog for `plan`. `name_of` gives the display name of a destination.
pub fn preview_spec(
    plan: &Plan,
    include_manual: bool,
    name_of: &dyn Fn(&Destination) -> String,
) -> DialogSpec {
    let moves = plan.move_count();
    let body = if moves == 0 {
        crate::lang::tr("Nothing to move. Icons change Corrals only; your files are never moved or deleted.")
    } else {
        crate::lang::tr("Icons change Corrals only. Your files stay exactly where they are.")
    };
    let mut spec = DialogSpec::new(
        crate::lang::tr(TITLE),
        body,
        if moves == 0 {
            crate::lang::tr("Close").to_string()
        } else {
            if moves == 1 { crate::lang::tr("Move 1 icon").to_string() } else { crate::trf!("Move {} icons", moves) }
        },
    );
    spec.width = 680.;
    spec.secondary = (moves > 0).then(|| crate::lang::tr("Cancel").to_string());

    let mut rows = Vec::new();
    if moves > 0 {
        rows.push(DialogRow::new(
            RowKind::Heading,
            crate::trf!("Will move ({})", moves),
        ));
        let mut moving: Vec<_> = plan
            .entries
            .iter()
            .filter(|e| e.status == PlanStatus::Move)
            .map(|e| (name_of(&e.to), e))
            .collect();
        moving.sort_by(|a, b| {
            (a.0.to_lowercase(), a.1.label.to_lowercase())
                .cmp(&(b.0.to_lowercase(), b.1.label.to_lowercase()))
        });
        for (destination, entry) in moving {
            rows.push(DialogRow::new(
                RowKind::Item,
                format!("{} \u{2192} {destination}", entry.label),
            ));
            let rule = entry.rule.as_deref().unwrap_or(crate::lang::tr("Default"));
            let why = entry.reasons.join("; ");
            rows.push(DialogRow::new(RowKind::Caption, format!("{rule}: {why}")));
        }
    }
    let unchecked = plan.unchecked_count();
    if unchecked > 0 {
        rows.push(DialogRow::new(
            RowKind::Heading,
            crate::trf!("Could not be checked ({})", unchecked),
        ));
        for entry in &plan.entries {
            if let PlanStatus::Unchecked(reason) = &entry.status {
                rows.push(DialogRow::new(RowKind::Item, entry.label.clone()));
                let rule = entry.rule.as_deref().unwrap_or(crate::lang::tr("Round-up"));
                rows.push(DialogRow::new(
                    RowKind::Caption,
                    crate::trf!("{}: {} It stays where it is.", rule, reason),
                ));
            }
        }
    }
    let manual = plan.manual_count();
    let included = plan.entries.iter().filter(|e| e.clear_manual).count();
    if manual > 0 {
        rows.push(DialogRow::new(
            RowKind::Heading,
            crate::trf!("Skipped, placed by you ({})", manual),
        ));
    }
    rows.push(DialogRow::new(
        RowKind::Heading,
        crate::trf!("No change ({})", plan.unchanged_count()),
    ));
    for warning in &plan.warnings {
        rows.push(DialogRow::new(RowKind::Caption, warning.clone()));
    }
    spec.rows = rows;
    if manual > 0 || included > 0 || include_manual {
        spec.checks
            .push(Checkbox::new(crate::lang::tr(INCLUDE_MANUAL), include_manual));
    }
    spec
}
