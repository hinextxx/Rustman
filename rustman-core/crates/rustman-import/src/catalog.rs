//! Two explicit offline selection adapters share a staged import surface.
use crate::{
    har::HarCatalog,
    openapi_catalog::{Inspection, OpenApiCatalog, Operation},
    review::{self, Format, Review},
};

#[derive(Debug)]
pub enum Catalog {
    OpenApi(OpenApiCatalog),
    Har(HarCatalog),
}
impl Catalog {
    pub fn parse(input: &str, format: Format) -> Result<Self, &'static str> {
        match format {
            Format::OpenApi => OpenApiCatalog::parse(input).map(Self::OpenApi),
            Format::Har => HarCatalog::parse(input).map(Self::Har),
            _ => Err("This source does not support entry selection"),
        }
    }
    pub fn format(&self) -> Format {
        match self {
            Self::OpenApi(_) => Format::OpenApi,
            Self::Har(_) => Format::Har,
        }
    }
    pub fn entries(&self) -> &[Operation] {
        match self {
            Self::OpenApi(c) => c.operations(),
            Self::Har(c) => c.entries(),
        }
    }
    pub fn notice(&self) -> &'static str {
        match self {
            Self::OpenApi(_) => {
                "Direct operations only; referenced path items are not resolved. Templates may contain sensitive examples."
            }
            Self::Har(_) => {
                "Saved request definitions only, not wire replay. Query/user info is hidden in this list, not removed from the retained source. Inspect reveals sensitive fields. Responses are not imported."
            }
        }
    }
    pub fn inspect(&self, index: usize) -> Result<Inspection, &'static str> {
        match self {
            Self::OpenApi(c) => c.inspect(index),
            Self::Har(c) => c.inspect(index),
        }
    }
    pub fn review(&self, selected: &[usize]) -> Result<Review, &'static str> {
        match self {
            Self::OpenApi(c) => Ok(review::review(
                &c.selection_source(selected)?,
                Format::OpenApi,
                "",
                "",
            )),
            Self::Har(c) => Ok(c.review(selected)),
        }
    }
}
