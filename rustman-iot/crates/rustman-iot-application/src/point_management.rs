//! Atomic edits of client definitions; selection never changes acquisition flags.
use std::collections::BTreeSet;
use crate::{Point, PointList, validate_point_lists};

#[derive(Clone, Debug)]
pub enum PointEdit {
    Enabled(BTreeSet<String>, bool),
    Duplicate(BTreeSet<String>),
    Delete(BTreeSet<String>),
    DuplicateList,
    DeleteList,
}

pub fn matches_query(point: &Point, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    [&point.name, &point.target, &point.data_type, &point.unit.to_string()]
        .iter().any(|value| value.to_lowercase().contains(&query))
}

/// Creates an empty local definition; no connection or acquisition state exists here.
/// # Errors
/// Rejects unsupported protocols, identity collisions and capacity before changing input.
pub fn create_list(lists: &[PointList], protocol: rustman_iot_api::ProtocolId, id: String) -> Result<Vec<PointList>, String> {
    validate_point_lists(lists)?;
    let name = (1..=lists.len() + 1).map(|n| format!("Point list {n}"))
        .find(|name| lists.iter().all(|list| &list.name != name)).ok_or("No available point-list name")?;
    let mut result = lists.to_vec();
    result.push(PointList { id, name, protocol, interval_ms: 1000, points: vec![] });
    validate_point_lists(&result)?;
    Ok(result)
}

/// Applies form metadata and an optional point as one local transaction.
/// # Errors
/// Rejects invalid form input and stale identities without partially applying edits.
pub fn apply_form(lists: &[PointList], id: &str, name: String, interval_ms: u64,
    point: Option<Point>, editing: Option<&str>) -> Result<Vec<PointList>, String> {
    validate_point_lists(lists)?;
    let mut result = lists.to_vec();
    let list = result.iter_mut().find(|l| l.id == id).ok_or("Point list no longer exists")?;
    list.name = name;
    list.interval_ms = interval_ms;
    if let Some(point) = point {
        point.read_request(&list.protocol)?;
        if let Some(editing) = editing {
            let old = list.points.iter_mut().find(|p| p.id == editing).ok_or("Edited point no longer exists")?;
            if point.id != editing { return Err("Edited point identity changed".into()); }
            *old = point;
        } else {
            list.points.push(point);
        }
    }
    validate_point_lists(&result)?;
    Ok(result)
}

/// Produces an all-or-nothing candidate. The caller owns idle/scope admission.
/// # Errors
/// Rejects stale identities, invalid definitions, capacity or generated collisions.
pub fn edit_points(lists: &[PointList], list_id: &str, action: &PointEdit,
    mut new_id: impl FnMut() -> String) -> Result<Vec<PointList>, String> {
    validate_point_lists(lists)?;
    let index = lists.iter().position(|list| list.id == list_id).ok_or("Point list no longer exists")?;
    let mut result = lists.to_vec();
    match action {
        PointEdit::DuplicateList => {
            let mut copy = lists[index].clone();
            copy.id = new_id();
            copy.name = copy_name(&copy.name, lists.iter().map(|l| l.name.as_str()));
            for point in &mut copy.points { point.id = new_id(); }
            result.push(copy);
        }
        PointEdit::DeleteList => { result.remove(index); }
        PointEdit::Enabled(ids, _) | PointEdit::Duplicate(ids) | PointEdit::Delete(ids) => {
            if ids.is_empty() || ids.iter().any(|id| !lists[index].points.iter().any(|p| &p.id == id)) {
                return Err("Select existing points; the selection is empty or stale".into());
            }
            let points = &mut result[index].points;
            match action {
                PointEdit::Enabled(_, enabled) => for p in points.iter_mut().filter(|p| ids.contains(&p.id)) { p.enabled = *enabled; },
                PointEdit::Delete(_) => points.retain(|p| !ids.contains(&p.id)),
                PointEdit::Duplicate(_) => {
                    for original in lists[index].points.iter().filter(|p| ids.contains(&p.id)) {
                        let mut copy = original.clone();
                        copy.id = new_id();
                        copy.name = copy_name(&copy.name, points.iter().map(|p| p.name.as_str()));
                        points.push(copy);
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    validate_point_lists(&result)?;
    Ok(result)
}

fn copy_name<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> String {
    let names: BTreeSet<_> = names.collect();
    for i in 1.. {
        let suffix = format!(" (copy {i})");
        let mut end = name.len().min(128 - suffix.len());
        while !name.is_char_boundary(end) { end -= 1; }
        let candidate = format!("{}{suffix}", &name[..end]);
        if !names.contains(candidate.as_str()) { return candidate; }
    }
    unreachable!()
}
