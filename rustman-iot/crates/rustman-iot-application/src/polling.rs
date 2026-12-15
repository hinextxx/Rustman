use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustman_iot_api::{DataValue, OperationRequest};

use crate::{is_modbus, validate_point_lists, Point, PointList};

#[derive(Clone, Debug)]
pub struct PointSample {
    pub raw: Option<DataValue>,
    pub decoded: Option<DataValue>,
    pub error: Option<String>,
    pub received_ms: u128,
}

#[derive(Clone, Debug)]
pub struct ReadBatch {
    pub request: Result<OperationRequest, String>,
    points: Vec<(Point, usize, usize)>,
}

/// Plans in user order. Disabled/invalid points, units and address gaps are barriers.
pub fn plan_reads(list: &PointList) -> Vec<ReadBatch> {
    let mut result: Vec<ReadBatch> = Vec::new();
    let mut may_merge = false;
    for point in &list.points {
        if !point.enabled {
            may_merge = false;
            continue;
        }
        let request = point.read_request(&list.protocol);
        let range = is_modbus(&list.protocol)
            .then(|| point.modbus_range())
            .transpose()
            .ok()
            .flatten();
        let mut merged = false;
        if may_merge && request.is_ok() {
            if let (Some(last), Some(range)) = (result.last_mut(), range.as_ref()) {
                if let Ok(previous) = &mut last.request {
                    let first = &last.points[0].0;
                    if let Ok(start) = first.modbus_range() {
                        let count = previous.quantity.unwrap_or(1);
                        if first.unit == point.unit
                            && start.area == range.area
                            && u32::from(start.address) + count == u32::from(range.address)
                            && count + range.quantity <= range.limit
                        {
                            last.points.push((
                                point.clone(),
                                count as usize,
                                range.quantity as usize,
                            ));
                            previous.quantity = Some(count + range.quantity);
                            merged = true;
                        }
                    }
                }
            }
        }
        may_merge = request.is_ok() && range.is_some();
        if !merged {
            let count = range.map_or(0, |r| r.quantity as usize);
            result.push(ReadBatch {
                request,
                points: vec![(point.clone(), 0, count)],
            });
        }
    }
    result
}

/// Describes the initial schedule only; exception fallback may add individual reads.
pub fn read_plan_message(list: &PointList) -> String {
    if !is_modbus(&list.protocol) {
        return "Sequential multi-read; values are not an atomic device snapshot.".into();
    }
    let plan = plan_reads(list);
    let exchanges = plan.iter().filter(|batch| batch.request.is_ok()).count();
    let invalid = plan.iter().filter(|batch| batch.request.is_err()).count();
    let units = plan.iter().filter(|batch| batch.request.is_ok())
        .map(|batch| batch.points[0].0.unit).collect::<std::collections::BTreeSet<_>>().len();
    let enabled = list.points.iter().filter(|point| point.enabled).count();
    format!("Reading {enabled} enabled points in {exchanges} initial exchanges across {units} units; {invalid} invalid definitions stay local. Device exceptions split grouped reads; transport failures stop. Values are not an atomic snapshot.")
}

/// Bounded sequential scheduling. The host executes at most one exchange per step.
pub struct PointPoller {
    pub list: PointList,
    pub samples: BTreeMap<String, PointSample>,
    pub finished: bool,
    repeat: bool,
    next_cycle: Instant,
    pending: VecDeque<ReadBatch>,
}

impl PointPoller {
    /// Creates a read-only schedule; no live state is persisted.
    ///
    /// # Errors
    /// Rejects invalid definitions and lists without enabled points.
    pub fn new(list: PointList, repeat: bool, now: Instant) -> Result<Self, String> {
        validate_point_lists(std::slice::from_ref(&list))?;
        if !list.points.iter().any(|p| p.enabled) {
            return Err("Select at least one enabled point".into());
        }
        Ok(Self {
            list,
            samples: BTreeMap::new(),
            finished: false,
            repeat,
            next_cycle: now,
            pending: VecDeque::new(),
        })
    }

    /// Resumes only a repeating read schedule, retaining values and their original times.
    pub fn resume(&mut self, now: Instant) -> bool {
        if !self.repeat { return false; }
        self.pending.clear();
        self.next_cycle = now;
        self.finished = false;
        true
    }

    pub fn invalidate_samples(&mut self, message: &str) {
        for sample in self.samples.values_mut() {
            if sample.error.is_none() { sample.error = Some(message.into()); }
        }
    }

    pub fn next(&mut self, now: Instant) -> Option<ReadBatch> {
        if self.finished {
            return None;
        }
        if self.pending.is_empty() {
            if now < self.next_cycle {
                return None;
            }
            self.pending = plan_reads(&self.list).into();
            self.next_cycle = now + Duration::from_millis(self.list.interval_ms);
        }
        self.pending.pop_front()
    }

    /// Applies an exchange. Non-transport batch failures fall back to single reads.
    pub fn complete(
        &mut self,
        batch: ReadBatch,
        result: &Result<DataValue, String>,
        fatal: bool,
        now: Instant,
    ) {
        if result.is_err() && !fatal && batch.points.len() > 1 {
            for (point, _, count) in batch.points.into_iter().rev() {
                self.pending.push_front(ReadBatch {
                    request: point.read_request(&self.list.protocol),
                    points: vec![(point, 0, count)],
                });
            }
            return;
        }
        let received_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        for (point, offset, count) in batch.points {
            let raw = result.clone().and_then(|raw| {
                if !is_modbus(&self.list.protocol) {
                    return Ok(raw);
                }
                let DataValue::List(values) = raw else {
                    return Err("Expected Modbus list".into());
                };
                values
                    .get(offset..offset + count)
                    .map(|v| DataValue::List(v.to_vec()))
                    .ok_or_else(|| "Truncated batch response".into())
            });
            let decoded = raw
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|r| point.decode(&self.list.protocol, r));
            let previous = self.samples.get(&point.id);
            // Retain the value, raw representation and successful receipt time together.
            let sample = match decoded {
                Ok(decoded) => PointSample {
                    raw: raw.ok(),
                    decoded: Some(decoded),
                    error: None,
                    received_ms,
                },
                Err(error) => PointSample {
                    raw: previous.and_then(|p| p.raw.clone()),
                    decoded: previous.and_then(|p| p.decoded.clone()),
                    error: Some(error),
                    received_ms: previous.map_or(0, |p| p.received_ms),
                },
            };
            self.samples.insert(point.id, sample);
        }
        if fatal {
            self.pending.clear();
            self.finished = true;
        } else if self.pending.is_empty() {
            self.finished = !self.repeat;
            // Skip all missed periods, rather than queuing catch-up cycles.
            if self.next_cycle <= now {
                self.next_cycle = now + Duration::from_millis(self.list.interval_ms);
            }
        }
    }
}
