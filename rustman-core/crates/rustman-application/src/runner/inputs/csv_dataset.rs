//! CSV decoding preserves strings; explicit mapping feeds the existing run-input contract.
use super::{DatasetRow, NamedInput, RuntimeInputs, MAX_DATASET_ROWS, MAX_INPUT_BYTES};
use std::collections::HashSet;
use zeroize::Zeroize;

pub struct CsvDataset {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
}
impl Drop for CsvDataset {
    fn drop(&mut self) {
        for row in &mut self.rows {
            for cell in row {
                cell.zeroize();
            }
        }
    }
}
impl std::fmt::Debug for CsvDataset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CsvDataset")
            .field("columns", &self.headers.len())
            .field("rows", &self.rows.len())
            .finish()
    }
}
impl CsvDataset {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_INPUT_BYTES {
            return Err("CSV exceeds 256 KiB".into());
        }
        let mut reader = csv::ReaderBuilder::new().flexible(false).from_reader(bytes);
        let headers: Vec<String> = reader
            .headers()
            .map_err(|_| "CSV header must be UTF-8")?
            .iter()
            .map(str::to_owned)
            .collect();
        let mut names = HashSet::new();
        if headers.is_empty()
            || headers.len() > 128
            || headers.iter().any(|h| {
                h.is_empty()
                    || h.len() > 128
                    || h.trim() != h
                    || h.chars().any(char::is_control)
                    || !names.insert(h)
            })
        {
            return Err("CSV requires 1-128 unique, nonempty column names (at most 128 bytes, no surrounding whitespace)".into());
        }
        let mut dataset = Self {
            headers,
            rows: vec![],
        };
        for (index, record) in reader.records().enumerate() {
            if index >= MAX_DATASET_ROWS {
                return Err("CSV exceeds 100 data rows".into());
            }
            let record = record.map_err(|_| {
                format!(
                    "CSV data row {}: invalid UTF-8 or inconsistent column count",
                    index + 1
                )
            })?;
            if record.iter().any(|v| v.len() > 16384) {
                return Err(format!("CSV data row {}: cell exceeds 16 KiB", index + 1));
            }
            dataset
                .rows
                .push(record.iter().map(str::to_owned).collect());
        }
        if dataset.rows.is_empty() {
            return Err("CSV has no data rows".into());
        }
        Ok(dataset)
    }
    pub fn headers(&self) -> &[String] {
        &self.headers
    }
    pub fn rows(&self) -> &[Vec<String>] {
        &self.rows
    }
    pub fn map(
        &self,
        mapping: &[Option<String>],
        allowed: &[String],
    ) -> Result<RuntimeInputs, String> {
        if mapping.len() != self.headers.len() {
            return Err("Map each CSV column or explicitly skip it".into());
        }
        let mut names = HashSet::new();
        for name in mapping.iter().flatten() {
            if !allowed.contains(name) || !names.insert(name) {
                return Err("Map columns to distinct declared runtime variables".into());
            }
        }
        if names.is_empty() {
            return Err("Map at least one CSV column to a runtime variable".into());
        }
        let mut inputs = RuntimeInputs::default();
        for (index, row) in self.rows.iter().enumerate() {
            let mut variables = vec![];
            for (col, name) in mapping.iter().enumerate() {
                if let Some(name) = name {
                    if row[col].is_empty() {
                        return Err(format!("CSV data row {}, column {}: an empty cell cannot supply a runtime value", index + 1, col + 1));
                    }
                    variables.push(NamedInput {
                        name: name.clone(),
                        value: row[col].clone(),
                    });
                }
            }
            inputs.dataset.push(DatasetRow { variables });
        }
        inputs.validate()?;
        Ok(inputs)
    }
}
