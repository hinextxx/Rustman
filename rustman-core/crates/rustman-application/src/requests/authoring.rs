//! Documentation and ordered table metadata, never passed to transports.
use crate::documents::StorageError;
use rustman_domain::request::{HttpBody, InputRow, ProtocolDefinition, RequestDefinition};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestTable {
    Parameters,
    Headers,
    Form,
    Variables,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredRow {
    pub enabled: bool,
    pub key: String,
    pub value: String,
    pub description: String,
}

impl std::fmt::Debug for AuthoredRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthoredRow").finish_non_exhaustive()
    }
}

impl AuthoredRow {
    pub fn input(&self) -> InputRow {
        InputRow {
            enabled: self.enabled,
            key: self.key.clone(),
            value: self.value.clone(),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestAuthoring {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notes: String,
    #[serde(deserialize_with = "unique_tables")]
    tables: BTreeMap<RequestTable, Vec<String>>,
}

impl std::fmt::Debug for RequestAuthoring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestAuthoring")
            .field("tables", &self.tables.len())
            .finish()
    }
}

impl RequestAuthoring {
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.notes.is_empty()
    }
    pub fn notes(&self) -> &str {
        &self.notes
    }
    pub fn set_notes(&mut self, notes: String) -> Result<(), StorageError> {
        crate::notes::validate(&notes)?;
        self.notes = notes;
        Ok(())
    }
    pub fn descriptions(&self, table: RequestTable) -> &[String] {
        self.tables.get(&table).map_or(&[], Vec::as_slice)
    }
    pub fn set_descriptions(&mut self, table: RequestTable, descriptions: Vec<String>) {
        if descriptions.iter().all(String::is_empty) {
            self.tables.remove(&table);
        } else {
            self.tables.insert(table, descriptions);
        }
    }
    pub fn validate(&self, definition: &RequestDefinition) -> Result<(), StorageError> {
        crate::notes::validate(&self.notes)?;
        if self
            .tables
            .values()
            .flatten()
            .map(String::len)
            .sum::<usize>()
            > 1024 * 1024
        {
            return Err(StorageError::InvalidInput(
                "Request descriptions exceed 1 MiB".into(),
            ));
        }
        for (table, notes) in &self.tables {
            let rows = table.rows(definition)?;
            if notes.len() != rows.len()
                || notes.len() > 10_000
                || notes.iter().any(|note| note.len() > 64 * 1024)
                || notes.iter().map(String::len).sum::<usize>() > 1024 * 1024
            {
                return Err(StorageError::InvalidInput(
                    "Request descriptions exceed limits or do not match their table rows".into(),
                ));
            }
        }
        Ok(())
    }
    pub fn validate_transition(
        &self,
        previous: &RequestDefinition,
        next: &RequestDefinition,
    ) -> Result<(), StorageError> {
        for table in self.tables.keys() {
            if table.rows(previous)? != table.rows(next)? {
                return Err(StorageError::InvalidInput(
                    "Update table rows and descriptions together to preserve authoring data".into(),
                ));
            }
        }
        self.validate(next)
    }
    pub fn apply_rows(
        &mut self,
        definition: &mut RequestDefinition,
        table: RequestTable,
        rows: Vec<AuthoredRow>,
    ) -> Result<(), StorageError> {
        let inputs = rows.iter().map(AuthoredRow::input).collect();
        match table {
            RequestTable::Variables => definition.variables = inputs,
            RequestTable::Parameters => match &mut definition.protocol {
                ProtocolDefinition::Http(http) => http.parameters = inputs,
                ProtocolDefinition::Websocket(ws) => ws.parameters = inputs,
                _ => return Err(unsupported()),
            },
            RequestTable::Headers => match &mut definition.protocol {
                ProtocolDefinition::Http(http) => http.headers = inputs,
                ProtocolDefinition::Websocket(ws) => ws.headers = inputs,
                ProtocolDefinition::Graphql(graphql) => graphql.headers = inputs,
                _ => return Err(unsupported()),
            },
            RequestTable::Form => match &mut definition.protocol {
                ProtocolDefinition::Http(http) => http.body = HttpBody::Form { rows: inputs },
                _ => return Err(unsupported()),
            },
        }
        self.set_descriptions(table, rows.into_iter().map(|row| row.description).collect());
        self.validate(definition)
    }
}

impl RequestTable {
    pub fn rows(self, definition: &RequestDefinition) -> Result<&[InputRow], StorageError> {
        match (self, &definition.protocol) {
            (Self::Variables, _) => Ok(&definition.variables),
            (Self::Parameters, ProtocolDefinition::Http(http)) => Ok(&http.parameters),
            (Self::Parameters, ProtocolDefinition::Websocket(ws)) => Ok(&ws.parameters),
            (Self::Headers, ProtocolDefinition::Http(http)) => Ok(&http.headers),
            (Self::Headers, ProtocolDefinition::Websocket(ws)) => Ok(&ws.headers),
            (Self::Headers, ProtocolDefinition::Graphql(graphql)) => Ok(&graphql.headers),
            (Self::Form, ProtocolDefinition::Http(http)) => match &http.body {
                HttpBody::Form { rows } => Ok(rows),
                _ => Err(unsupported()),
            },
            _ => Err(unsupported()),
        }
    }
}

fn unsupported() -> StorageError {
    StorageError::InvalidInput("This request does not support the selected table".into())
}

fn unique_tables<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<RequestTable, Vec<String>>, D::Error> {
    struct Tables;
    impl<'de> serde::de::Visitor<'de> for Tables {
        type Value = BTreeMap<RequestTable, Vec<String>>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("unique request tables")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut tables = BTreeMap::new();
            while let Some((table, notes)) = map.next_entry()? {
                if tables.insert(table, notes).is_some() {
                    return Err(serde::de::Error::custom("Duplicate request table"));
                }
            }
            Ok(tables)
        }
    }
    deserializer.deserialize_map(Tables)
}
