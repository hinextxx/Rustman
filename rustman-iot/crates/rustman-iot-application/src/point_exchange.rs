//! Client definition exchange policy; no files, UI, sessions or device operations.
use crate::{Point, PointList, MAX_POINT_LISTS, MAX_POINTS, validate_point_lists};
use rustman_iot_api::ProtocolId;
use serde::{Deserialize, Serialize};

pub const CLIENT_POINT_DOCUMENT_KIND: &str = "rustman.client-point-list";
pub const CLIENT_POINT_DOCUMENT_VERSION: u32 = 1;
pub const MAX_CLIENT_POINT_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientPointDefinition {
    pub name: String,
    pub enabled: bool,
    pub target: String,
    pub count: u32,
    pub data_type: String,
    pub unit: u8,
    pub address_base: u8,
    pub byte_swap: bool,
    pub word_order: String,
    pub scale: String,
    pub offset: String,
}

impl From<&Point> for ClientPointDefinition {
    fn from(p: &Point) -> Self {
        Self { name: p.name.clone(), enabled: p.enabled, target: p.target.clone(), count: p.count,
            data_type: p.data_type.clone(), unit: p.unit, address_base: p.address_base,
            byte_swap: p.byte_swap, word_order: p.word_order.clone(), scale: p.scale.clone(), offset: p.offset.clone() }
    }
}

impl ClientPointDefinition {
    fn point(&self, id: String) -> Point {
        Point { id, name: self.name.clone(), enabled: self.enabled, target: self.target.clone(), count: self.count,
            data_type: self.data_type.clone(), unit: self.unit, address_base: self.address_base,
            byte_swap: self.byte_swap, word_order: self.word_order.clone(), scale: self.scale.clone(), offset: self.offset.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientPointDocument {
    pub kind: String,
    pub version: u32,
    pub protocol: ProtocolId,
    pub name: String,
    pub interval_ms: u64,
    pub points: Vec<ClientPointDefinition>,
}

impl ClientPointDocument {
    /// Exports only applied definitions, never device values or local identities.
    pub fn from_list(list: &PointList) -> Self {
        Self { kind: CLIENT_POINT_DOCUMENT_KIND.into(), version: CLIENT_POINT_DOCUMENT_VERSION,
            protocol: list.protocol.clone(), name: list.name.clone(), interval_ms: list.interval_ms,
            points: list.points.iter().map(ClientPointDefinition::from).collect() }
    }

    /// Validates the entire document, including disabled rows, without device I/O.
    /// # Errors
    /// Rejects a foreign document, unsupported protocol, invalid definitions or capacity.
    pub fn validate(&self) -> Result<(), String> {
        if self.kind != CLIENT_POINT_DOCUMENT_KIND || self.version != CLIENT_POINT_DOCUMENT_VERSION {
            return Err("Expected a current Rustman client point-list document, not service definitions".into());
        }
        if self.points.is_empty() || self.points.len() > MAX_POINTS {
            return Err(format!("Client point lists must contain 1..{MAX_POINTS} points for exchange"));
        }
        let list = PointList { id: "validation".into(), name: self.name.clone(), protocol: self.protocol.clone(),
            interval_ms: self.interval_ms, points: self.points.iter().enumerate().map(|(i,p)| p.point(format!("point-{i}"))).collect() };
        validate_point_lists(std::slice::from_ref(&list))?;
        for (index, point) in list.points.iter().enumerate() {
            if point.address_base > 1 || !matches!(point.word_order.as_str(), "big" | "little")
                || point.data_type.trim().is_empty()
                || [&point.scale, &point.offset].iter().any(|n| n.parse::<f64>().map_or(true, |v| !v.is_finite())) {
                return Err(format!("Point {}: invalid address convention, word order, type or scaling", index + 1));
            }
            point.read_request(&self.protocol).map_err(|e| format!("Point {}: {e}", index + 1))?;
        }
        Ok(())
    }
}

/// Creates a new inactive definition list. The caller admits it only after preview.
/// # Errors
/// Rejects changed protocols, capacity, invalid definitions or colliding generated IDs.
pub fn import_client_point_list(existing: &[PointList], document: &ClientPointDocument,
    expected: &ProtocolId, mut new_id: impl FnMut() -> String) -> Result<Vec<PointList>, String> {
    if existing.len() >= MAX_POINT_LISTS { return Err(format!("At most {MAX_POINT_LISTS} point lists are supported")); }
    document.validate()?;
    if &document.protocol != expected { return Err(format!("This list is for {}, not {expected}", document.protocol)); }
    let mut name = document.name.clone();
    for number in 2..=MAX_POINT_LISTS + 1 {
        if !existing.iter().any(|l| l.protocol == *expected && l.name == name) { break; }
        let suffix = format!(" ({number})");
        let mut stem = document.name.clone();
        while stem.len() + suffix.len() > 128 { stem.pop(); }
        name = format!("{stem}{suffix}");
    }
    let mut lists = existing.to_vec();
    lists.push(PointList { id: new_id(), name, protocol: expected.clone(), interval_ms: document.interval_ms,
        points: document.points.iter().map(|p| p.point(new_id())).collect() });
    validate_point_lists(&lists)?;
    Ok(lists)
}

/// Appends validated definitions atomically without changing runtime state or existing IDs.
/// # Errors
/// Rejects a changed list/protocol, invalid rows, capacity or identity collisions.
pub fn append_client_points(
    existing: &[PointList],
    list_id: &str,
    expected: &ProtocolId,
    points: &[ClientPointDefinition],
    mut new_id: impl FnMut() -> String,
) -> Result<Vec<PointList>, String> {
    let index = existing.iter().position(|list| list.id == list_id)
        .ok_or("Select an existing client list")?;
    let list = &existing[index];
    if &list.protocol != expected { return Err("Client protocol changed; reopen the paste".into()); }
    if points.is_empty() || list.points.len().saturating_add(points.len()) > MAX_POINTS {
        return Err(format!("Paste must add at least one row and keep the list within {MAX_POINTS} points"));
    }
    let mut document = ClientPointDocument::from_list(list);
    document.points = points.to_vec();
    document.validate()?;
    let mut lists = existing.to_vec();
    lists[index].points.extend(points.iter().map(|point| point.point(new_id())));
    validate_point_lists(&lists)?;
    Ok(lists)
}
