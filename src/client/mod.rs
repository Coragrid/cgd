mod models;
mod transport;

pub use models::*;
pub use transport::{ApiResponse, ByteSink, CoragridClient, EvidenceImageQuery, RefusalObserver};

#[cfg(test)]
pub(crate) const TEST_DOCUMENT_METADATA: &str = r#"{
  "data": {
    "id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
    "object": "document",
    "lifecycle": { "status": "active" },
    "company_id": "co_014d2pf2dbsqqg28t5cy4tqkff",
    "source": {
      "system": "official_company_register",
      "record_id": "filing-2025-001"
    },
    "document_type": "annual_accounts",
    "document_category": "financials",
    "title": "Example Robotics Oy annual accounts 2025",
    "file_name": "annual-accounts-2025.pdf",
    "content_type": "application/pdf",
    "file_extension": "pdf",
    "sha256": "a81b16f0b370d0f2070064197422a79a4afaca7c47e520bc2af2e2594e7f5457",
    "byte_size": 42000,
    "filed_at": "2026-06-14T09:10:00Z",
    "published_date": "2026-06-14",
    "published_at": "2026-06-14T09:10:00Z",
    "collected_at": "2026-07-15T07:00:00Z",
    "availability": "metadata_only",
    "access": { "metadata": true, "bytes": false }
  }
}"#;
